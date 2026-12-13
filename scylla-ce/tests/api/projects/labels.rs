//! The tests of the labels of the jobs: a pipeline asks labels from its creation, its file keeps
//! them, a job keeps them, and only a runner with each of them gets the job.

use std::time::Duration;

use scylla_domain::projects::pipelines::PipelineHolder;
use scylla_proto::agents::v1::open_stream_response::Message as Down;
use scylla_proto::apps::v1::Host;
use scylla_proto::pipelines::v1::PipelineFileFormat;
use scylla_testkit::{exec_node, text};
use sqlx::PgPool;

use super::runs::{connect, host, pipeline, runner};
use crate::{app, assert_invalid_field};

/// A job with labels goes only to a runner with each of them, from its host or from the admins.
/// While no such runner is online, the job tells why it waits. A new label of the admins gives
/// the job to the runner at once.
#[sqlx::test(migrations = false)]
async fn a_job_with_labels_goes_only_to_a_runner_with_the_labels(pool: PgPool) {
    // given
    let app = app(pool).await;
    let (owner, workspace, _, pipeline) = pipeline(&app, vec![exec_node("deploy", &[])]).await;
    let version = app.get_pipeline(owner, &pipeline).await.unwrap().version;
    let labels = ["deploy", "linux"];
    app.set_pipeline_labels(owner, &pipeline, version, &labels)
        .await
        .unwrap();
    let mut ci = runner(&app, owner, workspace, true, 2, "").await;
    let mut prod = runner(&app, owner, workspace, true, 2, "").await;

    // when
    let job = text(&app.run_pipeline(owner, &pipeline).await.unwrap().id).to_owned();
    let waiting = app.get_job(owner, &job).await.unwrap();
    let to_ci = ci.next(Duration::from_millis(500)).await;
    let prod_app = prod.key.app.clone();
    app.set_app_labels(owner, &prod_app, &["deploy"])
        .await
        .unwrap();
    let dispatch = prod.dispatch().await;

    // then
    assert_eq!(waiting.agent_labels, labels);
    assert_eq!(waiting.waiting_reason, "NO_AGENT_WITH_LABELS");
    assert!(!matches!(to_ci, Some(Down::Dispatch(_))), "{to_ci:?}");
    assert_eq!(text(&dispatch.job_id), job);
    let placed = app.get_job(owner, &job).await.unwrap();
    assert_eq!(text(&placed.agent_id), prod_app);
}

/// A label that a runner suggests in its hello never places a job. The job waits until an admin
/// gives the label with `SetAppLabels`.
#[sqlx::test(migrations = false)]
async fn a_suggested_label_never_places_a_job(pool: PgPool) {
    // given
    let app = app(pool).await;
    let (owner, workspace, _, pipeline) = pipeline(&app, vec![exec_node("deploy", &[])]).await;
    let version = app.get_pipeline(owner, &pipeline).await.unwrap().version;
    app.set_pipeline_labels(owner, &pipeline, version, &["deploy"])
        .await
        .unwrap();
    let (key, token) = app.app_in(owner, workspace, true).await;
    app.grant(&[PipelineHolder::RUNNER.of(workspace, key.actor())])
        .await;
    let suggesting = Host {
        suggested_labels: vec!["deploy".to_owned()],
        ..host(1, "")
    };
    let mut runner = connect(&app, key, &token, suggesting, true).await;

    // when
    let job = text(&app.run_pipeline(owner, &pipeline).await.unwrap().id).to_owned();
    let early = runner.next(Duration::from_millis(500)).await;
    let waiting = app.get_job(owner, &job).await.unwrap();
    let runner_app = runner.key.app.clone();
    app.set_app_labels(owner, &runner_app, &["deploy"])
        .await
        .unwrap();
    let dispatch = runner.dispatch().await;

    // then
    assert!(!matches!(early, Some(Down::Dispatch(_))), "{early:?}");
    assert_eq!(waiting.waiting_reason, "NO_AGENT_WITH_LABELS");
    assert_eq!(text(&dispatch.job_id), job);
}

/// A pipeline gets its labels with its creation, so its first job already asks them.
#[sqlx::test(migrations = false)]
async fn create_pipeline_keeps_the_labels(pool: PgPool) {
    // given
    let app = app(pool).await;
    let owner = app.user().await;
    let project = app.create_project(owner, "alpha").await.unwrap();
    let project = text(&project.id).to_owned();
    let labels = ["deploy", "linux"];

    // when
    let nodes = vec![exec_node("deploy", &[])];
    let created = app.create_pipeline_with_labels(owner, &project, nodes, &labels);
    let created = created.await.unwrap();
    let pipeline = text(&created.id).to_owned();
    let read = app.get_pipeline(owner, &pipeline).await.unwrap();
    let job = app.run_pipeline(owner, &pipeline).await.unwrap();

    // then
    assert_eq!(created.agent.unwrap().labels, labels);
    assert_eq!(read.agent.unwrap().labels, labels);
    assert_eq!(job.agent_labels, labels);
}

/// The file of a pipeline keeps its labels in the key `runner`, in each format, and reads back to
/// the same labels.
#[sqlx::test(migrations = false)]
async fn export_pipeline_keeps_the_labels(pool: PgPool) {
    // given
    let app = app(pool).await;
    let owner = app.user().await;
    let project = app.create_project(owner, "alpha").await.unwrap();
    let project = text(&project.id).to_owned();
    let labels = ["deploy", "linux"];
    let nodes = vec![exec_node("deploy", &[])];
    let created = app.create_pipeline_with_labels(owner, &project, nodes, &labels);
    let pipeline = text(&created.await.unwrap().id).to_owned();
    let formats = [
        PipelineFileFormat::Toml,
        PipelineFileFormat::Yaml,
        PipelineFileFormat::Json,
    ];

    for format in formats {
        // when
        let exported = app.export_pipeline(owner, &pipeline, format).await.unwrap();
        let file = app
            .validate_pipeline_file(owner, &project, &exported.path, &exported.content)
            .await
            .unwrap();

        // then
        assert!(file.errors.is_empty(), "{format:?}: {:?}", file.errors);
        assert_eq!(file.agent.unwrap().labels, labels, "{format:?}");
    }
}

/// A job with no label goes to any runner, also to a runner with labels.
#[sqlx::test(migrations = false)]
async fn a_job_with_no_labels_goes_to_any_runner(pool: PgPool) {
    // given
    let app = app(pool).await;
    let (owner, workspace, _, pipeline) = pipeline(&app, vec![exec_node("build", &[])]).await;
    let mut labelled = runner(&app, owner, workspace, true, 1, "").await;
    let labelled_app = labelled.key.app.clone();
    app.set_app_labels(owner, &labelled_app, &["deploy"])
        .await
        .unwrap();

    // when
    let job = app.run_pipeline(owner, &pipeline).await.unwrap();
    let dispatch = labelled.dispatch().await;

    // then
    assert!(job.agent_labels.is_empty());
    assert_eq!(dispatch.job_id, job.id);
}

/// A new run keeps the labels of its job, also after a change of the labels of the pipeline.
/// The pipeline shows its labels, and an empty list removes them.
#[sqlx::test(migrations = false)]
async fn rerun_job_keeps_the_labels_of_its_job(pool: PgPool) {
    // given
    let app = app(pool).await;
    let (owner, _, _, pipeline) = pipeline(&app, vec![exec_node("deploy", &[])]).await;
    let version = app.get_pipeline(owner, &pipeline).await.unwrap().version;
    let set = app.set_pipeline_labels(owner, &pipeline, version, &["deploy"]);
    let set = set.await.unwrap();
    let first = text(&app.run_pipeline(owner, &pipeline).await.unwrap().id).to_owned();
    app.cancel_job(owner, &first).await.unwrap();
    let cleared = app.set_pipeline_labels(owner, &pipeline, set.version, &[]);
    let cleared = cleared.await.unwrap();

    // when
    let rerun = app.rerun_job(owner, &first).await.unwrap();
    let fresh = app.run_pipeline(owner, &pipeline).await.unwrap();

    // then
    assert_eq!(set.agent.unwrap().labels, ["deploy"]);
    assert!(cleared.agent.unwrap().labels.is_empty());
    assert_eq!(rerun.agent_labels, ["deploy"]);
    assert!(fresh.agent_labels.is_empty());
}

/// A pipeline asks labels of the form of a label, at most 16, and the refusal names the bad
/// value.
#[sqlx::test(migrations = false)]
async fn update_pipeline_checks_the_labels(pool: PgPool) {
    // given
    let app = app(pool).await;
    let (owner, _, _, pipeline) = pipeline(&app, vec![exec_node("build", &[])]).await;
    let version = app.get_pipeline(owner, &pipeline).await.unwrap().version;
    let many: Vec<String> = (0..17).map(|n| format!("l{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();

    // when
    let bad = app.set_pipeline_labels(owner, &pipeline, version, &["ok", "Not ok"]);
    let bad = bad.await;
    let too_many = app.set_pipeline_labels(owner, &pipeline, version, &many);
    let too_many = too_many.await;

    // then
    assert_invalid_field(&bad.unwrap_err(), "agent.labels[1]");
    assert_invalid_field(&too_many.unwrap_err(), "agent.labels");
}
