//! The tests of the names of an old install: its folder and its variables `SCYLLA_AGENT_*`.

use std::process::Stdio;
use std::time::Duration;

use scylla_domain::identity::actors::ActorId;
use scylla_domain::projects::pipelines::PipelineHolder;
use scylla_proto::pipelines::v1::{node, Exec, JobStatus};
use scylla_runner_sdk::RunnerConfig;
use scylla_testkit::{exec_node, text};
use sqlx::PgPool;

use super::{binary, join, new_code, server, stderr, Folder};

/// A runner with no option uses the file of an old install when it has no file of its own, and
/// reads the old variables `SCYLLA_AGENT_*`. It runs a job with the old join.
#[sqlx::test(migrations = false)]
async fn a_start_uses_the_old_file_and_the_old_variables(pool: PgPool) {
    #[cfg(unix)]
    if nix::unistd::geteuid().is_root() {
        return;
    }
    // given
    let (app, owner, url) = server(pool).await;
    let code = new_code(&app, owner).await;
    let folder = Folder::new();
    let dot = if cfg!(windows) { "" } else { "." };
    let old = folder.file(&format!("{dot}scylla-agent"));
    std::fs::create_dir_all(old.join("work")).unwrap();
    let joined = join(&old.join("agent.json"), &url, &code, &[]).await;
    assert!(joined.status.success(), "{}", stderr(&joined));
    let config = RunnerConfig::load(&old.join("agent.json")).unwrap();
    let workspace = app.workspace_of(owner).await;
    let id = ActorId::parse(&config.app_id).unwrap();
    app.grant(&[PipelineHolder::RUNNER.of(workspace, id)]).await;
    let project = text(&app.create_project(owner, "alpha").await.unwrap().id).to_owned();
    let mut build = exec_node("build", &[]);
    build.step = Some(node::Step::Exec(Exec {
        argv: vec!["sh".to_owned(), "-c".to_owned(), "echo ok".to_owned()],
    }));
    let pipeline = app
        .create_pipeline(owner, &project, vec![build])
        .await
        .unwrap();
    std::fs::write(folder.file("docker"), "").unwrap();
    let system = std::env::var_os("PATH").unwrap_or_default();
    let mut path = vec![folder.0.clone()];
    path.extend(std::env::split_paths(&system));
    let mut start = binary();
    start.env("HOME", &folder.0).env("LOCALAPPDATA", &folder.0);
    start
        .env("PATH", std::env::join_paths(path).unwrap())
        .arg("run");
    start.env("SCYLLA_AGENT_CONTAINER_RUNTIME", "none");

    // when
    let _running = start.stderr(Stdio::null()).spawn().unwrap();
    let mut runtime = None;
    for _ in 0..300 {
        let read = app.get_app(owner, &config.app_id).await.unwrap();
        runtime = read
            .app
            .filter(|app| app.connected)
            .and_then(|app| app.host)
            .map(|host| host.container_runtime);
        if runtime.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let job = app.run_pipeline(owner, text(&pipeline.id)).await.unwrap();
    let mut status = 0;
    for _ in 0..300 {
        status = app.get_job(owner, text(&job.id)).await.unwrap().status;
        if status == JobStatus::Completed as i32 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // then
    assert_eq!(runtime.as_deref(), Some(""));
    assert_eq!(status, JobStatus::Completed as i32);
    assert!(!folder.file(&format!("{dot}scylla-runner")).exists());
}
