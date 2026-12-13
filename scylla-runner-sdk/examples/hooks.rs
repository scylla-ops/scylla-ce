//! A runner with a hook: it tells the start of each job on the node `.runner`, gives each node the
//! region of the machine, and keeps the end of each node in the log of the runner process.
//!
//! Run it as the official runner: `cargo run --example hooks -- run --help`.

use std::process::ExitCode;

use scylla_runner_sdk::{BoxFuture, Context, EnvVar, Error, Hook, Job, Node, Outcome, Runner};

/// A hook that gives each node the region of the machine, and tells the start of each job.
struct Region;

impl Hook for Region {
    fn name(&self) -> &str {
        "region"
    }

    fn before_job<'a>(&'a self, job: &'a Job, cx: &'a Context) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            cx.log.stdout(&format!("the job {} starts", job.id)).await;
            Ok(())
        })
    }

    fn before_node<'a>(
        &'a self,
        _job: &'a Job,
        node: &'a mut Node,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let region = std::env::var("ACME_REGION").map_err(|_| "ACME_REGION is not set")?;
            node.env.push(EnvVar::new("ACME_REGION", region, false));
            Ok(())
        })
    }

    fn after_node<'a>(
        &'a self,
        job: &'a Job,
        node: &'a Node,
        outcome: &'a mut Outcome,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let end = match outcome {
                Outcome::Completed => "completed",
                Outcome::Failed(_) => "failed",
                Outcome::Stopped => "stopped",
                _ => "other",
            };
            eprintln!("the node {} of the job {} ended: {end}", node.id(), job.id);
            Ok(())
        })
    }
}

/// Runs the command line of the runner `acme-runner` with the hook.
fn main() -> ExitCode {
    Runner::builder()
        .program("acme-runner", env!("CARGO_PKG_VERSION"))
        .suggest_label("acme")
        .hook(Region)
        .main()
}
