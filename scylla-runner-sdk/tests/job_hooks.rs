//! The tests of the job hooks against the real server of the Community edition: a failure before
//! the job, a failure after a job that completed, the order of two hooks, and the lines of a hook
//! on the node `.runner`. Keep at most 4 tests here.

pub mod support;

use scylla_proto::pipelines::v1::{JobStatus, NodeStatus};
use scylla_runner_sdk::{BoxFuture, Context, Error, Hook, Job, Node, Outcome, Runner};
use scylla_testkit::shell_node;
use sqlx::PgPool;
use support::Calls;

/// A hook that records its calls with its name, and can fail before or after the job.
struct TestHook {
    /// The name of the hook.
    name: &'static str,
    /// The record of the calls.
    calls: Calls,
    /// The error of `before_job`, if any.
    fail_before: Option<&'static str>,
    /// The error of `after_job`, if any.
    fail_after: Option<&'static str>,
}

impl TestHook {
    /// Makes a hook that does not fail.
    fn new(name: &'static str, calls: &Calls) -> Self {
        Self {
            name,
            calls: calls.clone(),
            fail_before: None,
            fail_after: None,
        }
    }

    /// Records a call, and returns its result.
    fn call(&self, call: &str, error: Option<&'static str>) -> BoxFuture<'_, Result<(), Error>> {
        self.calls.add(format!("{} {call}", self.name));
        Box::pin(async move { error.map_or(Ok(()), |error| Err(error.into())) })
    }
}

impl Hook for TestHook {
    fn name(&self) -> &str {
        self.name
    }

    fn before_job<'a>(
        &'a self,
        _job: &'a Job,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            cx.log.stdout(&format!("{} starts", self.name)).await;
            self.call("before_job", self.fail_before).await
        })
    }

    fn after_job<'a>(
        &'a self,
        _job: &'a Job,
        _outcome: &'a Outcome,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.call("after_job", self.fail_after)
    }

    fn before_node<'a>(
        &'a self,
        _job: &'a Job,
        _node: &'a mut Node,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.call("before_node", None)
    }

    fn after_node<'a>(
        &'a self,
        _job: &'a Job,
        _node: &'a Node,
        _outcome: &'a mut Outcome,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.call("after_node", None)
    }
}

/// An error of `before_job` skips each node, fails the job with a reason that names the hook,
/// and `after_job` runs.
#[sqlx::test(migrations = false)]
async fn before_job_fails_the_job_and_skips_each_node(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let hook = TestHook {
        fail_before: Some("the vault is closed"),
        ..TestHook::new("vault", &calls)
    };
    let runner = Runner::builder().hook(hook).build().unwrap();
    let running = support::start(&app, owner, runner).await;

    // when
    let nodes = vec![
        shell_node("build", &[], "true"),
        shell_node("test", &["build"], "true"),
    ];
    let id = support::run(&app, owner, nodes).await;
    let ended = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Failed as i32)
        .await;
    running.stop().await;

    // then
    let states: Vec<_> = ended.runs.iter().map(|run| run.status).collect();
    assert_eq!(states, vec![NodeStatus::Skipped as i32; 2]);
    assert_eq!(
        ended.error,
        "the hook vault failed before the job: the vault is closed"
    );
    assert_eq!(calls.all(), vec!["vault before_job", "vault after_job"]);
}

/// An error of `after_job` fails a job that completed.
#[sqlx::test(migrations = false)]
async fn after_job_fails_a_completed_job(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let hook = TestHook {
        fail_after: Some("the report did not upload"),
        ..TestHook::new("report", &calls)
    };
    let runner = Runner::builder().hook(hook).build().unwrap();
    let running = support::start(&app, owner, runner).await;

    // when
    let id = support::run(&app, owner, vec![shell_node("build", &[], "true")]).await;
    let ended = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Failed as i32)
        .await;
    running.stop().await;

    // then
    assert_eq!(ended.runs[0].status, NodeStatus::Completed as i32);
    assert_eq!(
        ended.error,
        "the hook report failed after the job: the report did not upload"
    );
}

/// Two hooks run their before-calls in the order of the registration, and their after-calls in
/// the reverse order.
#[sqlx::test(migrations = false)]
async fn two_hooks_run_in_order_and_after_calls_in_reverse(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let runner = Runner::builder()
        .hook(TestHook::new("first", &calls))
        .hook(TestHook::new("second", &calls))
        .build()
        .unwrap();
    let running = support::start(&app, owner, runner).await;

    // when
    let id = support::run(&app, owner, vec![shell_node("build", &[], "true")]).await;
    app.wait_for_job(owner, &id, |job| job.status == JobStatus::Completed as i32)
        .await;
    running.stop().await;

    // then
    assert_eq!(
        calls.all(),
        vec![
            "first before_job",
            "second before_job",
            "first before_node",
            "second before_node",
            "second after_node",
            "first after_node",
            "second after_job",
            "first after_job",
        ]
    );
}

/// A line that a job hook writes is in the logs of the job on the node `.runner`.
#[sqlx::test(migrations = false)]
async fn a_job_hook_writes_on_the_node_runner(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let runner = Runner::builder()
        .hook(TestHook::new("setup", &calls))
        .build()
        .unwrap();
    let running = support::start(&app, owner, runner).await;

    // when
    let id = support::run(&app, owner, vec![shell_node("build", &[], "true")]).await;
    app.wait_for_job(owner, &id, |job| job.status == JobStatus::Completed as i32)
        .await;
    let lines = app.job_lines(owner, &id, ".runner").await;
    running.stop().await;

    // then
    assert_eq!(lines, vec!["setup starts".to_owned()]);
}
