//! Unit tests of the background task of the queues, which the API shows only after 30 seconds:
//! the trim of a queue over the limit, and the delete of the dropped jobs.

use scylla_domain::identity::actors::Actor;
use scylla_domain::projects::jobs::JobId;
use scylla_domain::projects::pipelines::PipelineId;
use scylla_domain::projects::ProjectId;
use scylla_domain::tenancy::workspaces::WorkspaceId;
use sqlx::PgPool;

use super::super::queue;

/// Inserts `count` jobs of a pipeline that wait for an agent, with no route. Returns their ids,
/// oldest first.
async fn waiting(
    pool: &PgPool,
    (user, workspace, project, pipeline): &(Actor, WorkspaceId, ProjectId, PipelineId),
    count: usize,
) -> Vec<JobId> {
    let ids: Vec<JobId> = (0..count).map(|_| JobId::generate()).collect();
    let rows: Vec<_> = ids.iter().map(|id| id.to_db()).collect();
    sqlx::query!(
        "INSERT INTO jobs (id, pipeline_id, project_id, workspace_id, created_by, origin, status,
                           nodes, runs, need_container, need_conditions)
         SELECT id, $2, $3, $4, $5, 'manual', 'pending', '[]', '[]', false, false
         FROM unnest($1::uuid[]) AS id",
        &rows,
        pipeline.to_db(),
        project.to_db(),
        workspace.to_db(),
        user.id.to_db(),
    )
    .execute(pool)
    .await
    .unwrap();
    ids
}

/// Returns the ids of the jobs of a pipeline that wait for an agent, oldest first, and the number
/// of its dropped jobs.
async fn queue_of(pool: &PgPool, pipeline: PipelineId) -> (Vec<JobId>, i64) {
    let waiting = sqlx::query_scalar!(
        "SELECT id FROM jobs WHERE pipeline_id = $1 AND status = 'pending' ORDER BY id",
        pipeline.to_db()
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let dropped = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM jobs
           WHERE pipeline_id = $1 AND status = 'cancelled' AND cancel_reason = 'queue_full'
             AND error = 'Dropped: the queue of the pipeline is full'"#,
        pipeline.to_db()
    )
    .fetch_one(pool)
    .await
    .unwrap();
    (waiting.into_iter().map(JobId::from_db).collect(), dropped)
}

/// A queue of 120 jobs over the default limit of 30 drops its oldest jobs, 50 at each round, and
/// keeps the 30 newest ones. One row of the activity feed tells it.
#[sqlx::test(migrator = "crate::infra::db::MIGRATOR")]
async fn sweep_trims_an_old_queue_in_batches(pool: PgPool) {
    // given
    let place = super::place(&pool).await;
    let ids = waiting(&pool, &place, 120).await;

    // when
    let rounds = [
        queue::sweep(&pool).await.unwrap(),
        queue::sweep(&pool).await.unwrap(),
        queue::sweep(&pool).await.unwrap(),
    ];

    // then
    assert_eq!(rounds, [50, 40, 0]);
    let (kept, dropped) = queue_of(&pool, place.3).await;
    assert_eq!(kept, ids[90..].to_vec());
    assert_eq!(dropped, 90);
    let rows = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM activity WHERE kind = 'pipeline.queue_full'"#
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 1);
}

/// A limit of 0 keeps each job that waits.
#[sqlx::test(migrator = "crate::infra::db::MIGRATOR")]
async fn sweep_keeps_each_job_with_no_limit(pool: PgPool) {
    // given
    let place = super::place(&pool).await;
    waiting(&pool, &place, 40).await;
    sqlx::query!("UPDATE instance_settings SET pending_jobs_limit = 0")
        .execute(&pool)
        .await
        .unwrap();

    // when
    let dropped = queue::sweep(&pool).await.unwrap();

    // then
    assert_eq!(dropped, 0);
    assert_eq!(queue_of(&pool, place.3).await.0.len(), 40);
}

/// A dropped job goes 24 hours after its end, when no report of the job waits to go to its
/// provider. A younger dropped job and a job that a person cancelled stay.
#[sqlx::test(migrator = "crate::infra::db::MIGRATOR")]
async fn purge_deletes_the_old_dropped_jobs_with_no_report_to_send(pool: PgPool) {
    // given
    let place = super::place(&pool).await;
    let ids = waiting(&pool, &place, 4).await;
    let rows: Vec<_> = ids.iter().map(|id| id.to_db()).collect();
    sqlx::query!(
        "UPDATE jobs SET status = 'cancelled', cancel_reason = 'queue_full',
                         finished_at = now() - interval '25 hours'
         WHERE id = ANY($1)",
        &rows,
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE jobs SET finished_at = now() - interval '23 hours' WHERE id = $1",
        rows[1],
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE jobs SET cancel_reason = NULL WHERE id = $1",
        rows[2]
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "WITH connection AS (
             INSERT INTO vcs_connections (id, workspace_id, provider, auth_kind, external_id,
                                          account, account_kind, created_by)
             VALUES (gen_random_uuid(), $2, 'github', 'app_installation', '1', 'octo',
                     'organization', $3)
             RETURNING id)
         INSERT INTO vcs_reports (job_id, context, project_id, connection_id, mode, wanted_state,
                                  sequence)
         SELECT $1, 'scylla/build', $4, id, 'check_run', 'cancelled', 1 FROM connection",
        rows[3],
        place.1.to_db(),
        place.0.id.to_db(),
        place.2.to_db(),
    )
    .execute(&pool)
    .await
    .unwrap();

    // when
    let first = queue::purge(&pool).await.unwrap();
    sqlx::query!(
        "UPDATE vcs_reports SET state = 'sent' WHERE job_id = $1",
        rows[3]
    )
    .execute(&pool)
    .await
    .unwrap();
    let second = queue::purge(&pool).await.unwrap();

    // then
    assert_eq!((first, second), (1, 1));
    let left = sqlx::query_scalar!(
        "SELECT id FROM jobs WHERE pipeline_id = $1 ORDER BY id",
        place.3.to_db()
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(left, rows[1..3].to_vec());
}
