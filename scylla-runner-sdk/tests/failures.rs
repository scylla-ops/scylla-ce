//! The tests of the failure reasons against the real server of the Community edition: the masks
//! of a reason of a node and of a job, a hook that stops a node that ran, and a panic outside the
//! calls of the hooks and of the executor. Keep at most 4 tests here.

pub mod support;

use std::future::Future;
use std::pin::Pin;
use std::task::Poll;

use scylla_proto::pipelines::v1::{env_var, EnvVar as PipelineVar, JobStatus, NodeStatus};
use scylla_runner_sdk::{
    Attempt, BoxFuture, Context, EnvVar, Error, Executor, Exit, Hook, Job, Node, Outcome, Runner,
    Session,
};
use scylla_testkit::{shell_node, text};
use sqlx::PgPool;

/// A hook that fails before the job when it is told to, gives the node `secret` a masked token,
/// and stops the node `stopped` after it ran.
struct Faulty {
    /// `true` fails each job before its nodes.
    fail_job: bool,
}

impl Hook for Faulty {
    fn name(&self) -> &str {
        "faulty"
    }

    fn before_job<'a>(
        &'a self,
        _job: &'a Job,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let fail = self.fail_job;
        Box::pin(async move {
            match fail {
                true => Err("the vault refused s3cr3t".into()),
                false => Ok(()),
            }
        })
    }

    fn before_node<'a>(
        &'a self,
        _job: &'a Job,
        node: &'a mut Node,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        if node.id() == "secret" {
            node.env.push(EnvVar::new("TOKEN", "hook-s3cr3t", true));
        }
        Box::pin(async { Ok(()) })
    }

    fn after_node<'a>(
        &'a self,
        _job: &'a Job,
        node: &'a Node,
        outcome: &'a mut Outcome,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        if node.id() == "stopped" {
            *outcome = Outcome::Stopped;
        }
        Box::pin(async { Ok(()) })
    }
}

/// An executor that runs no process. The node `secret` fails with its token in the reason, and
/// the node `drop` returns a future that panics at its drop.
struct Broken;

impl Executor for Broken {
    fn open<'a>(
        &'a self,
        _job: &'a Job,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        Box::pin(async { Ok(Box::new(BrokenSession) as Box<dyn Session>) })
    }
}

/// The session of the executor that runs no process.
struct BrokenSession;

impl Session for BrokenSession {
    fn run<'a>(
        &'a self,
        attempt: &'a Attempt,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<Exit, Error>> {
        match attempt.node.id() {
            "drop" => Box::pin(Bomb),
            "secret" => {
                let token = attempt.env.iter().find(|var| var.name == "TOKEN");
                let token = token.map(|var| var.value.clone()).unwrap_or_default();
                Box::pin(async move { Err(format!("the login with {token} failed").into()) })
            }
            _ => Box::pin(async { Ok(Exit::with_code(0)) }),
        }
    }
}

/// A future that ends at once with the code 0, and panics at its drop.
struct Bomb;

impl Future for Bomb {
    type Output = Result<Exit, Error>;

    fn poll(self: Pin<&mut Self>, _cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
        Poll::Ready(Ok(Exit::with_code(0)))
    }
}

impl Drop for Bomb {
    fn drop(&mut self) {
        panic!("the future broke at its drop");
    }
}

/// Builds a runner with the faulty hook and the broken executor.
fn runner(fail_job: bool) -> Runner {
    Runner::builder()
        .hook(Faulty { fail_job })
        .executor(Broken)
        .build()
        .unwrap()
}

/// A node that fails with a value that a hook masked sends a reason with the mask, and the job
/// too.
#[sqlx::test(migrations = false)]
async fn a_node_failure_hides_the_masks_of_a_hook(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let running = support::start(&app, owner, runner(false)).await;

    // when
    let id = support::run(&app, owner, vec![shell_node("secret", &[], "true")]).await;
    let failed = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Failed as i32)
        .await;
    running.stop().await;

    // then
    assert_eq!(failed.runs[0].status, NodeStatus::Failed as i32);
    assert_eq!(failed.runs[0].error, "the login with *** failed");
    assert!(!failed.error.contains("hook-s3cr3t"), "{}", failed.error);
    assert!(failed.error.contains("***"), "{}", failed.error);
}

/// A hook that fails before the job with a masked value of the pipeline sends a reason with the
/// mask, in the job and in the logs of the runner.
#[sqlx::test(migrations = false)]
async fn a_job_failure_hides_the_masks_of_the_pipeline(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let project = text(&app.create_project(owner, "alpha").await.unwrap().id).to_owned();
    app.create_secret(owner, &project, "VAULT", "s3cr3t")
        .await
        .unwrap();
    let mut node = shell_node("build", &[], "true");
    node.env = vec![PipelineVar {
        name: "TOKEN".to_owned(),
        value: Some(env_var::Value::Secret("VAULT".to_owned())),
    }];
    let pipeline = app
        .create_pipeline(owner, &project, vec![node])
        .await
        .unwrap();
    let running = support::start(&app, owner, runner(true)).await;

    // when
    let job = app.run_pipeline(owner, text(&pipeline.id)).await.unwrap();
    let id = text(&job.id).to_owned();
    let failed = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Failed as i32)
        .await;
    let lines = app.job_lines(owner, &id, ".runner").await;
    running.stop().await;

    // then
    assert_eq!(
        failed.error,
        "the hook faulty failed before the job: the vault refused ***"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.ends_with("the vault refused ***")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("s3cr3t")),
        "{lines:?}"
    );
}

/// A hook that sets `Stopped` on a node that ran fails the node with a reason that names the
/// hook.
#[sqlx::test(migrations = false)]
async fn a_hook_that_stops_a_node_that_ran_fails_it(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let running = support::start(&app, owner, runner(false)).await;

    // when
    let id = support::run(&app, owner, vec![shell_node("stopped", &[], "true")]).await;
    let failed = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Failed as i32)
        .await;
    running.stop().await;

    // then
    assert_eq!(failed.runs[0].status, NodeStatus::Failed as i32);
    assert_eq!(
        failed.runs[0].error,
        "the hook faulty stopped a node that was not stopped"
    );
}

/// A panic outside the calls of the hooks and of the executor fails its node with the reason of
/// the panic, and fails the job.
#[sqlx::test(migrations = false)]
async fn a_panic_outside_the_calls_fails_the_node(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let running = support::start(&app, owner, runner(false)).await;

    // when
    let id = support::run(&app, owner, vec![shell_node("drop", &[], "true")]).await;
    let failed = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Failed as i32)
        .await;
    running.stop().await;

    // then
    assert_eq!(failed.runs[0].status, NodeStatus::Failed as i32);
    assert_eq!(
        failed.runs[0].error,
        "the node panicked: the future broke at its drop"
    );
}
