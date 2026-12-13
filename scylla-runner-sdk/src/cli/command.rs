//! The commands of a runner: `join` makes the key pair and joins an App, and `run` serves its
//! jobs until a stop: Ctrl+C, SIGTERM on Unix, Ctrl+Break, the close of the console or a
//! shutdown on Windows. `run` joins first when the file of the runner does not exist and a join
//! code is set. With `--service`, `run` is the Windows service `ScyllaRunner`. An error prints its
//! reason, and a refusal for good exits with the code 78. `--protocol` prints the runner protocol.

use std::future::Future;
use std::path::Path;
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{CommandFactory, FromArgMatches};

use super::args::{Cli, Command, RunArgs};
use super::paths::{container_runtime, old_variables};
use crate::jobs::LocalExecutor;
use crate::runner::{Runner, RunnerBuilder, RunnerError, Settings};
use crate::stream::RUNNER_PROTOCOL;

impl RunnerBuilder {
    /// Runs the command line of the runner: `join`, `run` with each flag and each environment
    /// variable, `--protocol`, and `--service` on Windows. Prints the reason of an error, and
    /// returns the exit code: 0, 1 for an error, 2 for a bad command line, and 78 for a refusal
    /// for good. Under `run`, the default executor is `LocalExecutor` with the container runtime
    /// of `--container-runtime`.
    pub fn main(self) -> ExitCode {
        // Check the runner, then read the command line with its program and its version.
        old_variables();
        let (program, version) = match self.check() {
            Ok((program, version, _)) => (program, version),
            Err(error) => return fail(self.name(), &error),
        };
        let mut command = command(&program, &version);
        let cli = command
            .try_get_matches_from_mut(std::env::args_os())
            .and_then(|matches| Cli::from_arg_matches(&matches))
            .unwrap_or_else(|error| error.format(&mut command).exit());

        // Run the command with the executor of `--container-runtime`.
        let build = |runtime| self.finish(program.clone(), LocalExecutor::new(runtime));
        match execute(cli, command, &program, build) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail(&program, &error),
        }
    }
}

/// Makes the command line with the name, the version and the text of the program.
fn command(program: &str, version: &str) -> clap::Command {
    let program: &'static str = Box::leak(program.to_owned().into_boxed_str());
    let version: &'static str = Box::leak(version.to_owned().into_boxed_str());
    Cli::command()
        .name(program)
        .version(version)
        .about(format!("The command line of `{program}`"))
}

/// Prints the reason of an error after the name of the program, and returns its exit code.
fn fail(program: &str, error: &RunnerError) -> ExitCode {
    eprintln!("{program}: {error}");
    ExitCode::from(error.exit_code())
}

/// Runs the command. With no command, prints the protocol for `--protocol`, else the help. `run`
/// builds its runner again with the container runtime of its options.
fn execute(
    cli: Cli,
    mut command: clap::Command,
    program: &str,
    build: impl FnOnce(Option<String>) -> Result<Runner, RunnerError>,
) -> Result<(), RunnerError> {
    let Some(subcommand) = cli.command else {
        if cli.protocol {
            println!("{RUNNER_PROTOCOL}");
            return Ok(());
        }
        command
            .error(ErrorKind::MissingSubcommand, "give a command: join or run")
            .exit()
    };
    match subcommand {
        Command::Join { url, code, force } => {
            logs();
            runtime()?.block_on(join(program, &cli.config, &url, &code, force))
        }
        Command::Run(args) => {
            let runner = build(container_runtime(&args.container_runtime))?;
            #[cfg(windows)]
            if args.service {
                return super::service::start(runner, cli.config, args);
            }
            logs();
            runtime()?.block_on(run(&runner, &cli.config, args, stop()))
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
pub(super) fn runtime() -> Result<tokio::runtime::Runtime, RunnerError> {
    tokio::runtime::Runtime::new().map_err(|error| RunnerError::System(error.to_string()))
}

/// Joins the App of a join code, and writes the file of the runner. Without `force`, a file that
/// exists stops the join before it uses the code.
async fn join(
    program: &str,
    path: &Path,
    url: &str,
    code: &str,
    force: bool,
) -> Result<(), RunnerError> {
    if path.exists() && !force {
        return Err(RunnerError::File(format!(
            "{} exists, so this machine joined before. `{program} run` uses this file, and `--force` \
             replaces it with a new key.",
            path.display()
        )));
    }
    let config = crate::join_and_save(path, url, code).await?;
    println!(
        "joined the app {}; the file is {}",
        config.app_id,
        path.display()
    );
    Ok(())
}

/// Joins first when the file of the runner does not exist and the options have a join code,
/// then runs the jobs until `stop`.
pub(super) async fn run(
    runner: &Runner,
    path: &Path,
    args: RunArgs,
    stop: impl Future<Output = ()>,
) -> Result<(), RunnerError> {
    let join_with = args.url.as_deref().zip(args.join_code.as_deref());
    let (config, joined) = crate::load_or_join(path, join_with).await?;
    if joined {
        println!(
            "joined the app {}; the file is {}",
            config.app_id,
            path.display()
        );
    }
    let mut settings = Settings::new(args.workspace_root);
    settings.capacity = args.capacity.max(1);
    settings.keep_workspace = args.keep_workspace;
    runner.run(config, settings, stop).await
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
