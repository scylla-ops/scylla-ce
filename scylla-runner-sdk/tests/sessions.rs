//! The tests of the session and of the work folder against the real server of the Community
//! edition: a session that opens after a cancel, a delete of a work folder that never returns,
//! and the image of the delete. Keep at most 4 tests here.

pub mod support;

use std::time::Duration;

#[cfg(unix)]
use scylla_domain::identity::actors::ActorId;
use scylla_proto::pipelines::v1::JobStatus;
use scylla_runner_sdk::{
    Attempt, BoxFuture, Context, Error, Executor, Exit, Job, LocalExecutor, Runner, Session,
};
#[cfg(unix)]
use scylla_runner_sdk::{Hook, Node};
use scylla_testkit::shell_node;
use sqlx::PgPool;
use support::Calls;

/// An executor that wraps `LocalExecutor` and records its calls. It can open a session only after
/// the stop signal, and never end the delete of a work folder.
struct Probe {
    /// The executor that runs the attempts.
    inner: LocalExecutor,
    /// The record of the calls.
    calls: Calls,
    /// `true` opens a session only after the stop signal.
    slow_open: bool,
    /// `true` never ends the delete of a work folder.
    stuck_remove: bool,
}

impl Executor for Probe {
    fn open<'a>(
        &'a self,
        job: &'a Job,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        Box::pin(async move {
            self.calls.add("open");
            if self.slow_open {
                cx.stop.wait().await;
            }
            let inner = self.inner.open(job, cx).await?;
            let calls = self.calls.clone();
            Ok(Box::new(Recorded { inner, calls }) as Box<dyn Session>)
        })
    }

    fn remove_workspace<'a>(&'a self, job: &'a Job) -> BoxFuture<'a, Result<(), Error>> {
        if !self.stuck_remove {
            return self.inner.remove_workspace(job);
        }
        self.calls.add("remove");
        Box::pin(std::future::pending())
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

/// Builds a runner with the probe.
fn runner(calls: &Calls, slow_open: bool, stuck_remove: bool) -> Runner {
    let probe = Probe {
        inner: LocalExecutor::new(None),
        calls: calls.clone(),
        slow_open,
        stuck_remove,
    };
    Runner::builder().executor(probe).build().unwrap()
}

/// A hook that gives the node `image` an image.
#[cfg(unix)]
struct Imager;

#[cfg(unix)]
impl Hook for Imager {
    fn before_node<'a>(
        &'a self,
        _job: &'a Job,
        node: &'a mut Node,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        if node.id() == "image" {
            node.image = Some("alpine:3".to_owned());
        }
        Box::pin(async { Ok(()) })
    }
}

/// A session that opens after a cancel, in the grace of its stop signal, gets its close.
#[sqlx::test(migrations = false)]
async fn a_session_that_opens_after_a_cancel_is_closed(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let running = support::start(&app, owner, runner(&calls, true, false)).await;
    let id = support::run(&app, owner, vec![shell_node("build", &[], "true")]).await;
    calls.wait_for("open").await;

    // when
    app.cancel_job(owner, &id).await.unwrap();
    calls.wait_for("close").await;
    let read = app.get_job(owner, &id).await.unwrap();
    running.stop().await;

    // then
    assert_eq!(calls.all(), vec!["open", "close"]);
    assert_eq!(read.status, JobStatus::Cancelled as i32);
}

/// A delete of a work folder that never returns is dropped at the cleanup limit, so the runner of
/// one job at a time takes the next job.
#[sqlx::test(migrations = false)]
async fn a_delete_that_never_returns_is_dropped_at_the_limit(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let calls = Calls::default();
    let limit = |settings: &mut scylla_runner_sdk::Settings| {
        settings.cleanup_limit = Duration::from_secs(1);
    };
    let running = support::start_with(&app, owner, runner(&calls, false, true), limit).await;

    // when
    let first = support::run(&app, owner, vec![shell_node("first", &[], "true")]).await;
    let next = support::run(&app, owner, vec![shell_node("next", &[], "true")]).await;
    let firsts = app
        .wait_for_job(owner, &first, |job| {
            job.status == JobStatus::Completed as i32
        })
        .await;
    let nexts = app
        .wait_for_job(owner, &next, |job| {
            job.status == JobStatus::Completed as i32
        })
        .await;
    running.stop().await;

    // then
    assert_eq!(firsts.status, JobStatus::Completed as i32);
    assert_eq!(nexts.status, JobStatus::Completed as i32);
    assert_eq!(
        calls.all()[..5],
        ["open", "close", "remove", "open", "close"]
    );
}

/// The delete of a work folder that the user cannot delete empties it with the image that a hook
/// gave a node.
#[cfg(unix)]
#[sqlx::test(migrations = false)]
async fn the_delete_uses_the_image_that_a_hook_gave(pool: PgPool) {
    use std::os::unix::fs::PermissionsExt;

    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let fake = std::env::temp_dir().join(format!("scylla-runtime-{}", ActorId::generate()));
    std::fs::create_dir_all(&fake).unwrap();
    let (script, args) = (fake.join("runtime"), fake.join("args"));
    let body = format!("#!/bin/sh\necho \"$@\" >> {}\n", args.display());
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let local = LocalExecutor::new(Some(script.display().to_string()));
    let runner = Runner::builder()
        .hook(Imager)
        .executor(local)
        .build()
        .unwrap();
    let running = support::start(&app, owner, runner).await;
    let lock = "mkdir sub && touch sub/file && chmod 555 sub";
    let nodes = vec![
        shell_node("image", &[], "true"),
        shell_node("lock", &[], lock),
    ];

    // when
    let id = support::run(&app, owner, nodes).await;
    let ended = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Completed as i32)
        .await;
    let mut called = String::new();
    for _ in 0..300 {
        called = std::fs::read_to_string(&args).unwrap_or_default();
        if called.contains("--entrypoint") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let sub = running.root.join(&id).join("sub");
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
    running.stop().await;
    std::fs::remove_dir_all(&fake).unwrap();

    // then
    assert_eq!(ended.status, JobStatus::Completed as i32);
    assert!(called.contains("--entrypoint find alpine:3"), "{called}");
}
