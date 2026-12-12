//! The tests of the queue of each pipeline: the limit of the jobs that wait for a runner, the drop
//! of the oldest ones with their reason, and the setting of the limit.

use scylla_domain::identity::actors::ActorId;
use scylla_proto::pipelines::v1::{Job, JobStatus};
use scylla_testkit::{exec_node, text, TestApp};
use sqlx::PgPool;
use tonic::Code;

use super::pipeline_summaries::request;
use super::runs::{pipeline, runner};
use crate::{app, assert_code};

/// The reason of a job that the server dropped from a full queue.
const QUEUE_FULL: &str = "QUEUE_FULL";

/// Runs a pipeline `count` times. Returns the ids of the jobs, oldest first.
async fn runs(app: &TestApp, owner: ActorId, pipeline: &str, count: usize) -> Vec<String> {
    let mut ids = Vec::new();
    for _ in 0..count {
        let job = app.run_pipeline(owner, pipeline).await.unwrap();
        ids.push(text(&job.id).to_owned());
    }
    ids
}

/// Reads the jobs of a list of ids.
async fn read(app: &TestApp, owner: ActorId, ids: &[String]) -> Vec<Job> {
    let mut jobs = Vec::new();
    for id in ids {
        jobs.push(app.get_job(owner, id).await.unwrap());
    }
    jobs
}

/// Returns the number of the rows of the activity feed of a kind.
async fn activity_rows(app: &TestApp, kind: &str) -> i64 {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM activity WHERE kind = $1"#,
        kind
    )
    .fetch_one(&app.pool)
    .await
    .unwrap()
}

/// Past the limit, a new run drops the oldest jobs of its pipeline that wait: they are cancelled
/// with the reason QUEUE_FULL and its error, also in the summary of the pipeline. Another pipeline
/// keeps its jobs. One row of the activity feed tells it, and no dropped job has a row of its end.
#[sqlx::test(migrations = false)]
async fn run_pipeline_drops_the_oldest_pending_job_at_the_limit(pool: PgPool) {
    // given
    let app = app(pool).await;
    let admin = app.admin().await;
    app.set_pending_jobs_limit(admin, 3).await.unwrap();
    let (owner, workspace, project, pipeline) = pipeline(&app, vec![exec_node("build", &[])]).await;
    let other = app
        .create_pipeline(owner, &project, vec![exec_node("test", &[])])
        .await
        .unwrap();
    let other = runs(&app, owner, text(&other.id), 1).await;

    // when
    let ids = runs(&app, owner, &pipeline, 5).await;
    let summaries = app
        .list_pipeline_summaries(owner, request(workspace))
        .await
        .unwrap();

    // then
    let jobs = read(&app, owner, &ids).await;
    for job in &jobs[..2] {
        assert_eq!(job.status, JobStatus::Cancelled as i32);
        assert_eq!(job.cancel_reason, QUEUE_FULL);
        assert_eq!(job.error, "Dropped: the queue of the pipeline is full");
        assert!(job.finished_at.is_some());
    }
    for job in &jobs[2..] {
        assert_eq!(job.status, JobStatus::Pending as i32);
        assert!(job.cancel_reason.is_empty());
    }
    let other = app.get_job(owner, &other[0]).await.unwrap();
    assert_eq!(other.status, JobStatus::Pending as i32);
    let summary = summaries
        .pipelines
        .iter()
        .find(|summary| text(&summary.pipeline_id) == pipeline)
        .unwrap();
    let reasons: Vec<_> = summary
        .recent
        .iter()
        .map(|job| job.cancel_reason.as_str())
        .collect();
    assert_eq!(reasons, ["", "", "", QUEUE_FULL, QUEUE_FULL]);
    assert_eq!(activity_rows(&app, "pipeline.queue_full").await, 1);
    assert_eq!(activity_rows(&app, "job.ended").await, 0);
}

/// A job that a runner took stays out of the count and never drops. A limit of 0 keeps each job
/// that waits.
#[sqlx::test(migrations = false)]
async fn a_taken_job_and_a_limit_of_zero_drop_nothing(pool: PgPool) {
    // given
    let app = app(pool).await;
    let admin = app.admin().await;
    app.set_pending_jobs_limit(admin, 1).await.unwrap();
    let (owner, workspace, _, pipeline) = pipeline(&app, vec![exec_node("build", &[])]).await;
    let mut busy = runner(&app, owner, workspace, true, 1, "").await;
    let taken = runs(&app, owner, &pipeline, 1).await;
    busy.dispatch().await;

    // when
    let limited = runs(&app, owner, &pipeline, 2).await;
    app.set_pending_jobs_limit(admin, 0).await.unwrap();
    let free = runs(&app, owner, &pipeline, 3).await;

    // then
    let status = |job: &Job| JobStatus::try_from(job.status).unwrap();
    let taken = app.get_job(owner, &taken[0]).await.unwrap();
    assert_ne!(status(&taken), JobStatus::Cancelled);
    let limited = read(&app, owner, &limited).await;
    assert_eq!(limited[0].cancel_reason, QUEUE_FULL);
    assert_eq!(status(&limited[1]), JobStatus::Pending);
    let free = read(&app, owner, &free).await;
    assert!(free.iter().all(|job| status(job) == JobStatus::Pending));
}

/// The default limit is 30. Only an instance admin changes it, and a value above 2147483647 is
/// refused.
#[sqlx::test(migrations = false)]
async fn update_instance_settings_changes_the_pending_jobs_limit(pool: PgPool) {
    // given
    let app = app(pool).await;
    let (admin, user) = (app.admin().await, app.user().await);

    // when
    let default = app.get_instance_settings(admin).await.unwrap();
    let refused = app.set_pending_jobs_limit(user, 5).await;
    let too_large = app.set_pending_jobs_limit(admin, u32::MAX).await;
    let changed = app.set_pending_jobs_limit(admin, 5).await.unwrap();

    // then
    assert_eq!(default.pending_jobs_limit, 30);
    assert_code(refused, Code::PermissionDenied);
    assert_code(too_large, Code::InvalidArgument);
    assert_eq!(changed.pending_jobs_limit, 5);
    assert_eq!(changed.workspace_limit, default.workspace_limit);
}
