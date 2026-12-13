//! The `scylla-runner` binary: the command line of the runner library, with `LocalExecutor` and
//! no hook.

use std::process::ExitCode;

/// Runs the command line of the official runner.
fn main() -> ExitCode {
    scylla_runner_sdk::Runner::builder().main()
}
