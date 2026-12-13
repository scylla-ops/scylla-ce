//! The arguments of the command line, with their environment variables and their defaults.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use super::paths::in_home;

/// The command line of a runner.
#[derive(Parser)]
pub(super) struct Cli {
    /// The file of the runner: its App and its private key.
    #[arg(
        long,
        env = "SCYLLA_RUNNER_CONFIG",
        default_value_os_t = in_home("runner.json", "agent.json"),
        global = true
    )]
    pub(super) config: PathBuf,
    /// Prints the runner protocol of this binary, and stops.
    #[arg(long)]
    pub(super) protocol: bool,
    /// The command.
    #[command(subcommand)]
    pub(super) command: Option<Command>,
}

/// The commands of the runner.
#[derive(Subcommand)]
pub(super) enum Command {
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
pub(super) struct RunArgs {
    /// The folder of the work folders of the jobs.
    #[arg(
        long,
        env = "SCYLLA_RUNNER_WORKSPACE_ROOT",
        default_value_os_t = in_home("work", "work")
    )]
    pub(super) workspace_root: PathBuf,
    /// The largest number of jobs at the same time.
    #[arg(long, env = "SCYLLA_RUNNER_CAPACITY", default_value_t = 1)]
    pub(super) capacity: u32,
    /// The container runtime: `auto` finds docker or podman in the PATH at each start, `none` runs
    /// no container step, and another value is the name of a program.
    #[arg(long, env = "SCYLLA_RUNNER_CONTAINER_RUNTIME", default_value = "auto")]
    pub(super) container_runtime: String,
    /// Keeps the work folder of each job after its end.
    #[arg(long, env = "SCYLLA_RUNNER_KEEP_WORKSPACE")]
    pub(super) keep_workspace: bool,
    /// The URL of the server, for a join before the run when the file of the runner does not
    /// exist.
    #[arg(long, env = "SCYLLA_URL")]
    pub(super) url: Option<String>,
    /// The join code, for a join before the run when the file of the runner does not exist.
    #[arg(long, env = "SCYLLA_JOIN_CODE", hide_env_values = true)]
    pub(super) join_code: Option<String>,
    /// Runs as the Windows service `ScyllaRunner`, started by the service control manager.
    #[cfg(windows)]
    #[arg(long)]
    pub(super) service: bool,
}
