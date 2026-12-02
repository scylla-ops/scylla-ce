//! The SQL of the queue of each pipeline: the jobs that wait for an agent past the limit, the
//! pipelines over the limit, and the dropped jobs that the server deletes.

use scylla_domain::projects::jobs::JobId;
use scylla_domain::projects::pipelines::PipelineId;
use scylla_domain::projects::triggers::TriggerId;
use scylla_extension::Tx;
use time::OffsetDateTime;

/// Waits for the lock of the queue of a pipeline, until the end of the transaction: the jobs of a
/// pipeline drop one transaction at a time.
pub(crate) async fn lock(tx: &mut Tx<'_>, pipeline: PipelineId) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "SELECT pg_advisory_xact_lock(hashtextextended('pending_jobs:' || $1::uuid::text, 0))",
        pipeline.to_db(),
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Locks and returns at most `batch` jobs of a pipeline that wait for an agent, past the newest
/// `limit` ones, oldest first. A job that another transaction holds (a claim) is skipped.
pub(crate) async fn past_limit(
    tx: &mut Tx<'_>,
    pipeline: PipelineId,
    limit: u32,
    batch: i64,
) -> Result<Vec<JobId>, sqlx::Error> {
    let ids = sqlx::query_scalar!(
        "SELECT id FROM jobs
         WHERE id = ANY(ARRAY(SELECT id FROM jobs
                              WHERE pipeline_id = $1 AND status = 'pending' AND agent_id IS NULL
                              ORDER BY id DESC OFFSET $2 LIMIT $3))
           AND status = 'pending' AND agent_id IS NULL
         ORDER BY id
         FOR UPDATE SKIP LOCKED",
        pipeline.to_db(),
        i64::from(limit),
        batch,
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(ids.into_iter().map(JobId::from_db).collect())
}

/// Returns at most `count` pipelines with more than `limit` jobs that wait for an agent.
pub(crate) async fn over_limit(
    tx: &mut Tx<'_>,
    limit: u32,
    count: i64,
) -> Result<Vec<PipelineId>, sqlx::Error> {
    let ids = sqlx::query_scalar!(
        "SELECT pipeline_id FROM jobs
         WHERE status = 'pending' AND agent_id IS NULL
         GROUP BY pipeline_id HAVING count(*) > $1
         LIMIT $2",
        i64::from(limit),
        count,
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(ids.into_iter().map(PipelineId::from_db).collect())
}

/// Returns `true` when a job of a trigger waits for an agent.
pub(crate) async fn trigger_waits(
    tx: &mut Tx<'_>,
    trigger: TriggerId,
) -> Result<bool, sqlx::Error> {
    let waits = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM jobs
                          WHERE trigger_id = $1 AND status = 'pending' AND agent_id IS NULL)
           AS "waits!""#,
        trigger.to_db(),
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(waits)
}

/// Returns the name of a pipeline, or `None` if it does not exist.
pub(crate) async fn pipeline_name(
    tx: &mut Tx<'_>,
    pipeline: PipelineId,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!("SELECT name FROM pipelines WHERE id = $1", pipeline.to_db())
        .fetch_optional(&mut **tx)
        .await
}

/// Deletes at most `batch` dropped jobs that ended before `before`, when no report of the job
/// waits to go to its provider. Returns the number of jobs.
pub(crate) async fn purge_dropped(
    tx: &mut Tx<'_>,
    before: OffsetDateTime,
    batch: i64,
) -> Result<u64, sqlx::Error> {
    let done = sqlx::query!(
        "DELETE FROM jobs
         WHERE id IN (SELECT j.id FROM jobs j
                      WHERE j.cancel_reason = 'queue_full' AND j.finished_at < $1
                        AND NOT EXISTS (SELECT 1 FROM vcs_reports r
                                        WHERE r.job_id = j.id
                                          AND r.state IN ('sending', 'retrying'))
                      LIMIT $2)",
        before,
        batch,
    )
    .execute(&mut **tx)
    .await?;
    Ok(done.rows_affected())
}
