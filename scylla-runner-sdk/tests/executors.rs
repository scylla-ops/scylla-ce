//! The tests of the executors against the real server of the Community edition: an executor that
//! runs no process, the container runtime that the hello tells, and a wrapper of `LocalExecutor`.
//! Keep at most 4 tests here.

pub mod support;

#[cfg(unix)]
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(unix)]
use std::sync::Arc;
use std::time::Duration;

#[cfg(unix)]
use scylla_proto::pipelines::v1::Script;
use scylla_proto::pipelines::v1::{Container, JobStatus, NodeStatus};
#[cfg(unix)]
use scylla_runner_sdk::LocalExecutor;
use scylla_runner_sdk::{Attempt, BoxFuture, Context, Error, Executor, Exit, Job, Runner, Session};
use scylla_testkit::shell_node;
use sqlx::PgPool;

/// An executor that runs no process: each attempt writes a line and exits with the code 0.
struct Echo {
    /// The container runtime that the executor tells.
    runtime: Option<&'static str>,
}

impl Executor for Echo {
    fn container_runtime(&self) -> Option<&str> {
        self.runtime
    }

    fn open<'a>(
        &'a self,
        _job: &'a Job,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        Box::pin(async { Ok(Box::new(EchoSession) as Box<dyn Session>) })
    }
}

/// The session of the executor that runs no process.
struct EchoSession;

impl Session for EchoSession {
    fn run<'a>(
        &'a self,
        attempt: &'a Attempt,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Exit, Error>> {
        Box::pin(async move {
            let image = attempt.node.image.as_deref().unwrap_or("no image");
            cx.log
                .stdout(&format!("echo {} in {image}", attempt.node.id()))
                .await;
            Ok(Exit::with_code(0))
        })
    }
}

/// A wrapper of `LocalExecutor` that counts the opens of its sessions.
#[cfg(unix)]
struct Counted {
    /// The executor that runs the attempts.
    inner: LocalExecutor,
    /// The number of opens.
    opens: Arc<AtomicU32>,
}

#[cfg(unix)]
impl Executor for Counted {
    fn container_runtime(&self) -> Option<&str> {
        self.inner.container_runtime()
    }

    fn open<'a>(
        &'a self,
        job: &'a Job,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        self.inner.open(job, cx)
    }

    fn remove_workspace<'a>(&'a self, job: &'a Job) -> BoxFuture<'a, Result<(), Error>> {
        self.inner.remove_workspace(job)
    }
}

/// A test executor that runs no process returns lines and an exit code. The server gets the
/// lines and `NODE_COMPLETED`.
#[sqlx::test(migrations = false)]
async fn an_executor_with_no_process_sends_lines_and_an_exit(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let runner = Runner::builder()
        .executor(Echo { runtime: None })
        .build()
        .unwrap();
    let running = support::start(&app, owner, runner).await;

    // when
    let id = support::run(&app, owner, vec![shell_node("build", &[], "exit 1")]).await;
    let ended = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Completed as i32)
        .await;
    let lines = app.job_lines(owner, &id, "build").await;
    running.stop().await;

    // then
    assert_eq!(ended.runs[0].status, NodeStatus::Completed as i32);
    assert_eq!(ended.runs[0].exit_code, Some(0));
    assert_eq!(lines, vec!["echo build in no image".to_owned()]);
}

/// A job with a container goes to an executor with a container runtime, and not to an executor
/// with none.
#[sqlx::test(migrations = false)]
async fn a_container_job_goes_to_an_executor_with_a_runtime(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let none = Runner::builder()
        .executor(Echo { runtime: None })
        .build()
        .unwrap();
    let without = support::start(&app, owner, none).await;
    let mut step = shell_node("step", &[], "true");
    step.container = Some(Container {
        image: "alpine".to_owned(),
    });
    let id = support::run(&app, owner, vec![step]).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let waiting = app.get_job(owner, &id).await.unwrap();

    // when
    let some = Runner::builder()
        .executor(Echo {
            runtime: Some("acme-vm"),
        })
        .build()
        .unwrap();
    let with = support::start(&app, owner, some).await;
    let ended = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Completed as i32)
        .await;
    let lines = app.job_lines(owner, &id, "step").await;
    without.stop().await;
    with.stop().await;

    // then
    assert_eq!(waiting.status, JobStatus::Pending as i32);
    assert_eq!(ended.runs[0].status, NodeStatus::Completed as i32);
    assert_eq!(lines, vec!["echo step in alpine".to_owned()]);
}

/// An executor that wraps `LocalExecutor` runs a script node and a container node as the official
/// runner does, with the container runtime of the `LocalExecutor`.
#[cfg(unix)]
#[sqlx::test(migrations = false)]
async fn a_wrapper_of_local_executor_runs_a_script_and_a_container(pool: PgPool) {
    use std::os::unix::fs::PermissionsExt;

    // given
    let app = support::app(pool).await;
    let owner = app.user().await;
    let folder = std::env::temp_dir().join(format!("scylla-runtime-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join("fake-runtime");
    let script = format!("#!/bin/sh\necho \"$@\" > {}/args\n", folder.display());
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let opens = Arc::new(AtomicU32::new(0));
    let counted = opens.clone();
    let runtime = program.display().to_string();
    let runner = Runner::builder()
        .executor_with(move |_| Counted {
            inner: LocalExecutor::new(Some(runtime)),
            opens: counted,
        })
        .build()
        .unwrap();
    let running = support::start(&app, owner, runner).await;
    let mut script = shell_node("script", &[], "");
    script.step = Some(scylla_proto::pipelines::v1::node::Step::Script(Script {
        shell: 0,
        source: "echo from the script\n".to_owned(),
    }));
    let mut container = shell_node("container", &["script"], "true");
    container.container = Some(Container {
        image: "alpine".to_owned(),
    });

    // when
    let id = support::run(&app, owner, vec![script, container]).await;
    let ended = app
        .wait_for_job(owner, &id, |job| job.status == JobStatus::Completed as i32)
        .await;
    let lines = app.job_lines(owner, &id, "script").await;
    running.stop().await;
    let args = std::fs::read_to_string(folder.join("args")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&folder);

    // then
    assert_eq!(ended.runs[1].status, NodeStatus::Completed as i32);
    assert_eq!(lines, vec!["from the script".to_owned()]);
    assert!(args.starts_with("run --rm --name scylla-"), "{args}");
    assert!(args.contains("-w /work"), "{args}");
    assert!(args.contains("alpine sh -c true"), "{args}");
    assert_eq!(opens.load(Ordering::SeqCst), 1);
}
