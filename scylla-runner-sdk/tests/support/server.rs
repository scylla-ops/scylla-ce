//! The server of the tests, a runner of a test, the run of a pipeline, and a record of the calls
//! of the hooks.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use scylla_domain::identity::actors::ActorId;
use scylla_domain::projects::pipelines::PipelineHolder;
use scylla_proto::pipelines::v1::Node;
use scylla_runner_sdk::{Runner, RunnerError, Settings};
use scylla_testkit::{text, TestApp};
use sqlx::PgPool;
use tokio::sync::oneshot;

/// Starts the Community edition.
pub async fn app(pool: PgPool) -> TestApp {
    TestApp::spawn(pool, scylla_ce::edition()).await
}

/// A running runner of a test, and how to stop it.
pub struct Running {
    /// The folder of the work folders.
    pub root: PathBuf,
    /// Stops the runner.
    stop: Option<oneshot::Sender<()>>,
    /// The task of the runner.
    task: tokio::task::JoinHandle<Result<(), RunnerError>>,
}

impl Running {
    /// Stops the runner, and deletes its folders.
    pub async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        let _ = self.task.await;
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Joins a new runner in the workspace of the owner, gives it the role runner, and starts it with
/// the default settings.
pub async fn start(app: &TestApp, owner: ActorId, runner: Runner) -> Running {
    start_with(app, owner, runner, |_| {}).await
}

/// Joins a new runner in the workspace of the owner, gives it the role runner, and starts it with
/// the settings that `change` sets.
pub async fn start_with(
    app: &TestApp,
    owner: ActorId,
    runner: Runner,
    change: impl FnOnce(&mut Settings),
) -> Running {
    let workspace = app.workspace_of(owner).await;
    let created = app.create_app(owner, workspace, true).await.unwrap();
    let url = format!("http://{}", app.addr);
    let config = scylla_runner_sdk::join(&url, &created.join_code)
        .await
        .unwrap();
    let id = ActorId::parse(&config.app_id).unwrap();
    app.grant(&[PipelineHolder::RUNNER.of(workspace, id)]).await;
    let root = std::env::temp_dir().join(format!("scylla-runner-sdk-{}", ActorId::generate()));
    let mut settings = Settings::new(root.clone());
    change(&mut settings);
    let (stop, stopped) = oneshot::channel();
    let task = tokio::spawn(async move {
        runner
            .run(config, settings, async {
                let _ = stopped.await;
            })
            .await
    });
    Running {
        root,
        stop: Some(stop),
        task,
    }
}

/// Makes a project of the owner, a pipeline of the nodes, and runs it. Returns the id of the job.
pub async fn run(app: &TestApp, owner: ActorId, nodes: Vec<Node>) -> String {
    let project = text(&app.create_project(owner, "alpha").await.unwrap().id).to_owned();
    let pipeline = app.create_pipeline(owner, &project, nodes).await.unwrap();
    let job = app.run_pipeline(owner, text(&pipeline.id)).await.unwrap();
    text(&job.id).to_owned()
}

/// A record of calls, shared between the hooks and the test.
#[derive(Clone, Default)]
pub struct Calls(Arc<Mutex<Vec<String>>>);

impl Calls {
    /// Adds a call.
    pub fn add(&self, call: impl Into<String>) {
        self.0.lock().unwrap().push(call.into());
    }

    /// Returns the calls, in their order.
    pub fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// Waits until the record has this call, for at most 30 seconds.
    pub async fn wait_for(&self, call: &str) {
        for _ in 0..300 {
            if self.all().iter().any(|added| added == call) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no call {call}: {:?}", self.all());
    }
}
