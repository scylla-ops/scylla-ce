//! A runner with an executor that wraps `LocalExecutor`: it writes a line before each attempt,
//! then runs the attempt as the official runner does, with the container runtime of
//! `--container-runtime`.
//!
//! Run it as the official runner: `cargo run --example executor -- run --help`.

use std::process::ExitCode;

use scylla_runner_sdk::{
    Attempt, BoxFuture, Context, Error, Executor, Exit, Job, LocalExecutor, Runner, Session,
};

/// An executor that tells each attempt, then runs it with `LocalExecutor`.
struct Told(LocalExecutor);

impl Executor for Told {
    fn container_runtime(&self) -> Option<&str> {
        self.0.container_runtime()
    }

    fn open<'a>(
        &'a self,
        job: &'a Job,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        Box::pin(async move {
            let inner = self.0.open(job, cx).await?;
            Ok(Box::new(ToldSession(inner)) as Box<dyn Session>)
        })
    }

    fn remove_workspace<'a>(&'a self, job: &'a Job) -> BoxFuture<'a, Result<(), Error>> {
        self.0.remove_workspace(job)
    }
}

/// A session that tells each attempt, then runs it with the session of `LocalExecutor`.
struct ToldSession(Box<dyn Session>);

impl Session for ToldSession {
    fn run<'a>(
        &'a self,
        attempt: &'a Attempt,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Exit, Error>> {
        Box::pin(async move {
            let line = format!("attempt {} of {}", attempt.number, attempt.node.id());
            cx.log.stdout(&line).await;
            self.0.run(attempt, cx).await
        })
    }

    fn close<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, Result<(), Error>> {
        self.0.close(cx)
    }
}

/// Runs the command line of the runner `told-runner` with the executor.
fn main() -> ExitCode {
    Runner::builder()
        .program("told-runner", env!("CARGO_PKG_VERSION"))
        .executor_with(Told)
        .main()
}
