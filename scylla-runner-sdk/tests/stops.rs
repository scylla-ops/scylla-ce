//! The tests of the stops and the panics against the real server of the Community edition: the
//! cleanup calls after a cancel, a hook that never returns, and a panic in a hook and in the open
//! of a session. Keep at most 4 tests here.

pub mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use scylla_proto::pipelines::v1::{JobStatus, NodeStatus};
use scylla_runner_sdk::{
    Attempt, BoxFuture, Context, Error, Executor, Exit, Hook, Job, LocalExecutor, Node, Outcome,
    Runner, Session,
};
use scylla_testkit::shell_node;
use sqlx::PgPool;
use support::Calls;

/// A hook that records its calls. It can panic before the node `boom`, and never return after
/// the node `hang`.
struct StopHook {
    /// The record of the calls.
    calls: Calls,
}

impl Hook for StopHook {
    fn before_node<'a>(
        &'a self,
        _job: &'a Job,
        node: &'a mut Node,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        assert_ne!(node.id(), "boom", "the hook broke");
        Box::pin(async { Ok(()) })
    }

    fn after_node<'a>(
        &'a self,
        _job: &'a Job,
        node: &'a Node,
        _outcome: &'a mut Outcome,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.calls.add(format!("after_node {}", node.id()));
        let hang = node.id() == "hang";
        Box::pin(async move {
            if hang {
                std::future::pending::<()>().await;
            }
            Ok(())
        })
    }

    fn after_job<'a>(
        &'a self,
        _job: &'a Job,
        _outcome: &'a Outcome,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.calls.add("after_job");
        Box::pin(async { Ok(()) })
    }
}

/// An executor that wraps `LocalExecutor`, records the close of its sessions, and panics at its
/// first open when it is told to.
struct Recorder {
    /// The executor that runs the attempts.
    inner: LocalExecutor,
    /// The record of the calls.
    calls: Calls,
    /// `true` panics at the next open.
    panic: AtomicBool,
}

impl Executor for Recorder {
    fn open<'a>(
        &'a self,
        job: &'a Job,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        Box::pin(async move {
            assert!(
                !self.panic.swap(false, Ordering::SeqCst),
                "the cloud is down"
            );
            let inner = self.inner.open(job, cx).await?;
            let calls = self.calls.clone();
            Ok(Box::new(Recorded { inner, calls }) as Box<dyn Session>)
        })
    }
}

/// A session that records its close.
struct Recorded {
    /// The session that runs the attempts.
    inner: Box<dyn Session>,
    /// The record of the calls.
    calls: Calls,
}

impl Session for Recorded {
    fn run<'a>(
        &'a self,
        attempt: &'a Attempt,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Exit, Error>> {
        self.inner.run(attempt, cx)
    }

    fn close<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, Result<(), Error>> {
        self.calls.add("close");
        self.inner.close(cx)
    }
}

/// Builds a runner with the stop hook and the recorder.
fn runner(calls: &Calls, panic: bool) -> Runner {
    let recorder = Recorder {
        inner: LocalExecutor::new(None),
        calls: calls.clone(),
        panic: AtomicBool::new(panic),
    };
    let hook = StopHook {
        calls: calls.clone(),
    };
    Runner::builder()
        .hook(hook)
        .executor(recorder)
        .build()
        .unwrap()
}

/// A cancel of a running job calls `after_node`, the close of the session and `after_job`, and
/// the runner sends no event after it.
#[sqlx::test(migrations = false)]
async fn a_cancel_runs_the_cleanup_calls_and_sends_no_event(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let running = support::start(&app, owner, runner(&calls, false)).await;
    let id = support::run(&app, owner, vec![shell_node("wait", &[], "sleep 30")]).await;
    app.wait_for_job(owner, &id, |job| {
        job.runs[0].status == NodeStatus::Running as i32
    })
    .await;

    // when
    let cancelled = app.cancel_job(owner, &id).await.unwrap();
    calls.wait_for("after_job").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let read = app.get_job(owner, &id).await.unwrap();
    running.stop().await;

    // then
    assert_eq!(calls.all(), vec!["after_node wait", "close", "after_job"]);
    assert_eq!(read.status, JobStatus::Cancelled as i32);
    assert_eq!(read.runs, cancelled.runs);
}

/// A hook that never returns after a cancel is dropped at the cleanup limit. The job leaves the
/// set, so the runner of one job at a time takes the next job.
#[sqlx::test(migrations = false)]
async fn a_hook_that_never_returns_is_dropped_at_the_limit(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let limit = |settings: &mut scylla_runner_sdk::Settings| {
        settings.cleanup_limit = Duration::from_secs(1);
    };
    let running = support::start_with(&app, owner, runner(&calls, false), limit).await;
    let first = support::run(&app, owner, vec![shell_node("hang", &[], "sleep 30")]).await;
    app.wait_for_job(owner, &first, |job| {
        job.runs[0].status == NodeStatus::Running as i32
    })
    .await;

    // when
    let cancelled_at = Instant::now();
    app.cancel_job(owner, &first).await.unwrap();
    calls.wait_for("after_job").await;
    let dropped_after = cancelled_at.elapsed();
    let next = support::run(&app, owner, vec![shell_node("next", &[], "true")]).await;
    let ended = app
        .wait_for_job(owner, &next, |job| {
            job.status == JobStatus::Completed as i32
        })
        .await;
    running.stop().await;

    // then
    assert!(
        dropped_after >= Duration::from_secs(1) && dropped_after < Duration::from_secs(5),
        "{dropped_after:?}"
    );
    assert_eq!(
        calls.all(),
        vec![
            "after_node hang",
            "close",
            "after_job",
            "after_node next",
            "close",
            "after_job"
        ]
    );
    assert_eq!(ended.runs[0].status, NodeStatus::Completed as i32);
}

/// A panic in a hook fails the node with a reason, and the runner takes the next job.
#[sqlx::test(migrations = false)]
async fn a_panic_in_a_hook_fails_the_node(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let running = support::start(&app, owner, runner(&calls, false)).await;

    // when
    let first = support::run(&app, owner, vec![shell_node("boom", &[], "true")]).await;
    let failed = app
        .wait_for_job(owner, &first, |job| job.status == JobStatus::Failed as i32)
        .await;
    let next = support::run(&app, owner, vec![shell_node("next", &[], "true")]).await;
    let completed = app
        .wait_for_job(owner, &next, |job| {
            job.status == JobStatus::Completed as i32
        })
        .await;
    running.stop().await;

    // then
    assert_eq!(failed.runs[0].status, NodeStatus::Failed as i32);
    assert!(
        failed.runs[0].error.contains("panicked before the node"),
        "{}",
        failed.runs[0].error
    );
    assert!(
        failed.runs[0].error.contains("the hook broke"),
        "{}",
        failed.runs[0].error
    );
    assert_eq!(completed.runs[0].status, NodeStatus::Completed as i32);
}

/// A panic in the open of a session fails the job with a reason, and the runner takes the next
/// job.
#[sqlx::test(migrations = false)]
async fn a_panic_in_the_open_of_a_session_fails_the_job(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let running = support::start(&app, owner, runner(&calls, true)).await;

    // when
    let first = support::run(&app, owner, vec![shell_node("build", &[], "true")]).await;
    let failed = app
        .wait_for_job(owner, &first, |job| job.status == JobStatus::Failed as i32)
        .await;
    let next = support::run(&app, owner, vec![shell_node("build", &[], "true")]).await;
    let completed = app
        .wait_for_job(owner, &next, |job| {
            job.status == JobStatus::Completed as i32
        })
        .await;
    running.stop().await;

    // then
    assert_eq!(failed.runs[0].status, NodeStatus::Skipped as i32);
    assert_eq!(
        failed.error,
        "the executor panicked at the open of a session: the cloud is down"
    );
    assert_eq!(completed.runs[0].status, NodeStatus::Completed as i32);
}
