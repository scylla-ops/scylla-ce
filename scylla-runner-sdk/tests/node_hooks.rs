//! The tests of the node hooks against the real server of the Community edition: a variable and a
//! masked variable that a hook adds, a failure before the node, and an outcome that a hook
//! changes in the two directions. Keep at most 4 tests here.

pub mod support;

use scylla_proto::pipelines::v1::{JobStatus, NodeStatus};
use scylla_runner_sdk::{BoxFuture, Context, EnvVar, Error, Hook, Job, Node, Outcome, Runner};
use scylla_testkit::shell_node;
use sqlx::PgPool;
use support::Calls;

/// A hook that records its calls, and changes the node and the outcome with two functions.
struct TestHook {
    /// The record of the calls.
    calls: Calls,
    /// Changes the node before its attempts.
    before: fn(&mut Node) -> Result<(), Error>,
    /// Changes the outcome after the attempts.
    after: fn(&Node, &mut Outcome),
}

impl Hook for TestHook {
    fn name(&self) -> &str {
        "test-hook"
    }

    fn before_node<'a>(
        &'a self,
        _job: &'a Job,
        node: &'a mut Node,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.calls.add(format!("before_node {}", node.id()));
        let result = (self.before)(node);
        Box::pin(async move { result })
    }

    fn after_node<'a>(
        &'a self,
        _job: &'a Job,
        node: &'a Node,
        outcome: &'a mut Outcome,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.calls.add(format!("after_node {}", node.id()));
        (self.after)(node, outcome);
        Box::pin(async { Ok(()) })
    }
}

/// Builds a runner with one test hook.
fn runner(
    calls: &Calls,
    before: fn(&mut Node) -> Result<(), Error>,
    after: fn(&Node, &mut Outcome),
) -> Runner {
    let hook = TestHook {
        calls: calls.clone(),
        before,
        after,
    };
    Runner::builder()
        .program("test-runner", "1.0.0")
        .hook(hook)
        .build()
        .unwrap()
}

/// A variable that `before_node` adds is in the attempt, and a masked one shows as `***`.
#[sqlx::test(migrations = false)]
async fn before_node_adds_a_variable_and_a_masked_variable(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let add = |node: &mut Node| {
        node.env.push(EnvVar::new("GREETING", "hello", false));
        node.env.push(EnvVar::new("TOKEN", "s3cr3t", true));
        Ok(())
    };
    let running = support::start(&app, owner, runner(&calls, add, |_, _| {})).await;

    // when
    let nodes = vec![shell_node("build", &[], "echo $GREETING $TOKEN")];
    let id = support::run(&app, owner, nodes).await;
    let ended = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Completed as i32)
        .await;
    let lines = app.job_lines(owner, &id, "build").await;
    running.stop().await;

    // then
    assert_eq!(ended.runs[0].status, NodeStatus::Completed as i32);
    assert_eq!(lines, vec!["hello ***".to_owned()]);
}

/// An error of `before_node` fails the node with its reason and no attempt, and `after_node`
/// runs.
#[sqlx::test(migrations = false)]
async fn before_node_fails_the_node_with_no_attempt(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let fail = |_: &mut Node| Err("no access to the machine".into());
    let running = support::start(&app, owner, runner(&calls, fail, |_, _| {})).await;

    // when
    let mut build = shell_node("build", &[], "echo ran");
    build.retries = 2;
    let id = support::run(&app, owner, vec![build]).await;
    let ended = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Failed as i32)
        .await;
    let lines = app.job_lines(owner, &id, "build").await;
    running.stop().await;

    // then
    let reason = "the hook test-hook failed before the node: no access to the machine";
    assert_eq!(ended.runs[0].status, NodeStatus::Failed as i32);
    assert_eq!(ended.runs[0].attempt, 1);
    assert_eq!(ended.runs[0].error, reason);
    assert_eq!(lines, vec![format!("scylla-runner: {reason}")]);
    assert_eq!(calls.all(), vec!["before_node build", "after_node build"]);
}

/// `after_node` changes a failed node to completed, and the job completes.
#[sqlx::test(migrations = false)]
async fn after_node_completes_a_failed_node(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let complete = |_: &Node, outcome: &mut Outcome| *outcome = Outcome::Completed;
    let running = support::start(&app, owner, runner(&calls, |_| Ok(()), complete)).await;

    // when
    let id = support::run(&app, owner, vec![shell_node("build", &[], "exit 3")]).await;
    let ended = app
        .wait_for_job(owner, &id, |job| {
            job.status != JobStatus::Pending as i32 && job.status != JobStatus::Running as i32
        })
        .await;
    running.stop().await;

    // then
    assert_eq!(ended.status, JobStatus::Completed as i32, "{}", ended.error);
    assert_eq!(ended.runs[0].status, NodeStatus::Completed as i32);
}

/// `after_node` changes a completed node to failed, and a node with an `error` need on it runs.
#[sqlx::test(migrations = false)]
async fn after_node_fails_a_completed_node(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let fail = |node: &Node, outcome: &mut Outcome| {
        if node.id() == "build" {
            *outcome = Outcome::Failed("the hook refuses the build".to_owned());
        }
    };
    let running = support::start(&app, owner, runner(&calls, |_| Ok(()), fail)).await;

    // when
    let nodes = vec![
        shell_node("build", &[], "true"),
        shell_node("report", &["build:error"], "echo $SCYLLA_ERROR"),
    ];
    let id = support::run(&app, owner, nodes).await;
    let ended = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Failed as i32)
        .await;
    running.stop().await;

    // then
    let states: Vec<_> = ended
        .runs
        .iter()
        .map(|run| (run.node_id.as_str(), run.status))
        .collect();
    assert_eq!(
        states,
        vec![
            ("build", NodeStatus::Failed as i32),
            ("report", NodeStatus::Completed as i32),
        ]
    );
    assert_eq!(ended.runs[0].error, "the hook refuses the build");
}
