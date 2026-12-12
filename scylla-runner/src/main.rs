//! The `scylla-runner` binary: `join` makes the key pair and joins an App, and `run` serves its
//! jobs until a stop: Ctrl+C, SIGTERM on Unix, Ctrl+Break, the close of the console or a
//! shutdown on Windows. `run` joins first when the file of the runner does not exist and a join
//! code is set. With `--service`, `run` is the Windows service `ScyllaRunner`. An error prints its
//! reason, and a refusal for good exits with the code 78. `--protocol` prints the runner protocol
//! of the binary.

#[cfg(windows)]
mod service;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{Args, CommandFactory, Parser, Subcommand};
use scylla_runner_sdk::{RunnerError, Settings};

/// The command line of `scylla-runner`.
#[derive(Parser)]
#[command(version = scylla_proto::version::text(), about)]
struct Cli {
    /// The file of the runner: its App and its private key.
    #[arg(
        long,
        env = "SCYLLA_RUNNER_CONFIG",
        default_value_os_t = in_home("runner.json", "agent.json"),
        global = true
    )]
    config: PathBuf,
    /// Prints the runner protocol of this binary, and stops.
    #[arg(long)]
    protocol: bool,
    /// The command.
    #[command(subcommand)]
    command: Option<Command>,
}

/// The commands of the runner.
#[derive(Subcommand)]
enum Command {
    /// Makes a key pair, joins the App of a join code, and writes the file of the runner.
    Join {
        /// The URL of the server.
        url: String,
        /// The join code of the App.
        code: String,
        /// Replaces the file of the runner. The old key stays on the App until you revoke it.
        #[arg(long)]
        force: bool,
    },
    /// Connects to the server and runs the jobs until a stop.
    Run(RunArgs),
}

/// The options of `run`.
#[derive(Args)]
struct RunArgs {
    /// The folder of the work folders of the jobs.
    #[arg(
        long,
        env = "SCYLLA_RUNNER_WORKSPACE_ROOT",
        default_value_os_t = in_home("work", "work")
    )]
    workspace_root: PathBuf,
    /// The largest number of jobs at the same time.
    #[arg(long, env = "SCYLLA_RUNNER_CAPACITY", default_value_t = 1)]
    capacity: u32,
    /// The container runtime: `auto` finds docker or podman in the PATH at each start, `none` runs
    /// no container step, and another value is the name of a program.
    #[arg(long, env = "SCYLLA_RUNNER_CONTAINER_RUNTIME", default_value = "auto")]
    container_runtime: String,
    /// Keeps the work folder of each job after its end.
    #[arg(long, env = "SCYLLA_RUNNER_KEEP_WORKSPACE")]
    keep_workspace: bool,
    /// The URL of the server, for a join before the run when the file of the runner does not
    /// exist.
    #[arg(long, env = "SCYLLA_URL")]
    url: Option<String>,
    /// The join code, for a join before the run when the file of the runner does not exist.
    #[arg(long, env = "SCYLLA_JOIN_CODE", hide_env_values = true)]
    join_code: Option<String>,
    /// Runs as the Windows service `ScyllaRunner`, started by the service control manager.
    #[cfg(windows)]
    #[arg(long)]
    service: bool,
}

/// Reads the command line, runs the command, and prints the reason of an error.
fn main() -> ExitCode {
    old_variables();
    match execute(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("scylla-runner: {error}");
            ExitCode::from(error.exit_code())
        }
    }
}

/// Runs the command. With no command, prints the protocol for `--protocol`, else the help.
fn execute(cli: Cli) -> Result<(), RunnerError> {
    let Some(command) = cli.command else {
        if cli.protocol {
            println!("{}", scylla_runner_sdk::RUNNER_PROTOCOL);
            return Ok(());
        }
        Cli::command()
            .error(ErrorKind::MissingSubcommand, "give a command: join or run")
            .exit()
    };
    match command {
        Command::Join { url, code, force } => {
            logs();
            runtime()?.block_on(join(&cli.config, &url, &code, force))
        }
        Command::Run(args) => {
            #[cfg(windows)]
            if args.service {
                return service::start(cli.config, args);
            }
            logs();
            runtime()?.block_on(run(&cli.config, args, stop()))
        }
    }
}

/// Writes the logs to the standard error.
fn logs() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
}

/// Makes the runtime of the runner.
fn runtime() -> Result<tokio::runtime::Runtime, RunnerError> {
    tokio::runtime::Runtime::new().map_err(|error| RunnerError::System(error.to_string()))
}

/// Joins the App of a join code, and writes the file of the runner. Without `force`, a file that
/// exists stops the join before it uses the code.
async fn join(path: &Path, url: &str, code: &str, force: bool) -> Result<(), RunnerError> {
    if path.exists() && !force {
        return Err(RunnerError::File(format!(
            "{} exists, so this machine joined before. `scylla-runner run` uses this file, and \
             `--force` replaces it with a new key.",
            path.display()
        )));
    }
    let config = scylla_runner_sdk::join_and_save(path, url, code).await?;
    println!(
        "joined the app {}; the file is {}",
        config.app_id,
        path.display()
    );
    Ok(())
}

/// Joins first when the file of the runner does not exist and the options have a join code,
/// then runs the jobs until `stop`.
async fn run(
    path: &Path,
    args: RunArgs,
    stop: impl Future<Output = ()>,
) -> Result<(), RunnerError> {
    let join_with = args.url.as_deref().zip(args.join_code.as_deref());
    let (config, joined) = scylla_runner_sdk::load_or_join(path, join_with).await?;
    if joined {
        println!(
            "joined the app {}; the file is {}",
            config.app_id,
            path.display()
        );
    }
    let settings = Settings {
        workspace_root: args.workspace_root,
        capacity: args.capacity.max(1),
        container_runtime: container_runtime(&args.container_runtime),
        keep_workspace: args.keep_workspace,
        stream_life: None,
    };
    scylla_runner_sdk::run(config, settings, stop).await
}

/// Reads the choice of a container runtime: `auto` or no value finds `docker`, then `podman`, in
/// the `PATH`, and `none` is no runtime.
fn container_runtime(choice: &str) -> Option<String> {
    match choice {
        "none" => None,
        "auto" | "" => ["docker", "podman"]
            .into_iter()
            .find(|program| in_path(program))
            .map(str::to_owned),
        program => Some(program.to_owned()),
    }
}

/// Tells if a folder of the `PATH` has the program.
fn in_path(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|folder| {
        folder.join(program).is_file() || folder.join(format!("{program}.exe")).is_file()
    })
}

/// Copies each old variable `SCYLLA_AGENT_*` to its name `SCYLLA_RUNNER_*` when the new name is
/// not set.
fn old_variables() {
    for name in [
        "CONFIG",
        "WORKSPACE_ROOT",
        "CAPACITY",
        "CONTAINER_RUNTIME",
        "KEEP_WORKSPACE",
    ] {
        let new = format!("SCYLLA_RUNNER_{name}");
        if std::env::var_os(&new).is_some() {
            continue;
        }
        if let Some(value) = std::env::var_os(format!("SCYLLA_AGENT_{name}")) {
            std::env::set_var(new, value);
        }
    }
}

/// The path `new` in the folder of the runner, or the path `old` in the folder of an old install
/// when only this path exists, and this user owns it and its folder.
fn in_home(new: &str, old: &str) -> PathBuf {
    let new = home("scylla-runner").join(new);
    let old = home("scylla-agent").join(old);
    if !new.exists() && owned(&old) && old.parent().is_some_and(owned) {
        old
    } else {
        new
    }
}

/// Tells if `path` exists, and on Unix if this user owns it, with no follow of a link.
fn owned(path: &Path) -> bool {
    #[cfg(unix)]
    let owner = |meta: std::fs::Metadata| {
        std::os::unix::fs::MetadataExt::uid(&meta) == nix::unistd::geteuid().as_raw()
    };
    #[cfg(not(unix))]
    let owner = |_| true;
    std::fs::symlink_metadata(path).is_ok_and(owner)
}

/// The folder with the name `name`: `%LOCALAPPDATA%\<name>` on Windows. On Unix,
/// `/var/lib/<name>` for root, and `~/.<name>` for another user.
fn home(name: &str) -> PathBuf {
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join(name);
    }
    #[cfg(unix)]
    if !nix::unistd::geteuid().is_root() {
        if let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty()) {
            return PathBuf::from(home).join(format!(".{name}"));
        }
    }
    PathBuf::from("/var/lib").join(name)
}

/// Waits for Ctrl+C or a stop of the system.
async fn stop() {
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = system_stop() => {}
    }
}

/// Waits for SIGTERM.
#[cfg(unix)]
async fn system_stop() {
    if let Ok(mut signal) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        signal.recv().await;
    }
}

/// Waits for Ctrl+Break, the close of the console, or a shutdown.
#[cfg(windows)]
async fn system_stop() {
    use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};

    let (Ok(mut brk), Ok(mut close), Ok(mut shutdown)) =
        (ctrl_break(), ctrl_close(), ctrl_shutdown())
    else {
        return;
    };
    tokio::select! {
        _ = brk.recv() => {}
        _ = close.recv() => {}
        _ = shutdown.recv() => {}
    }
}
