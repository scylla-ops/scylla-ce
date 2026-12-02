//! The queue of each pipeline: its jobs that wait for an agent. Past the limit of the instance,
//! the oldest jobs of the pipeline drop: they are cancelled with the reason `queue_full`, their
//! reports record the end, and the owners get one notice each hour. The background task trims
//! the pipelines over the limit and deletes the dropped jobs 24 hours after their end.

use std::time::Duration;

use scylla_domain::projects::jobs::Job;
use scylla_domain::projects::pipelines::PipelineId;
use scylla_domain::projects::triggers::TriggerId;
use scylla_extension::{Event, Tx};
use sqlx::PgPool;
use time::OffsetDateTime;

use super::changed;
use super::runs::now;
use super::store::{jobs, queue};
use crate::features::activity;
use crate::features::notifications::{self, kinds};
use crate::features::platform::settings;
use crate::Error;

/// The most jobs that one transaction drops from a pipeline.
const BATCH: i64 = 50;

/// The most pipelines that one round of the background task trims.
const PIPELINES: i64 = 20;

/// The time that a dropped job stays after its end.
pub(crate) const RETENTION: Duration = Duration::from_secs(24 * 60 * 60);

/// The most dropped jobs that one round of the background task deletes.
const PURGE_BATCH: i64 = 500;

/// The kind of the object of a fact about a pipeline.
const PIPELINE: &str = "pipeline";

/// The jobs that a trim dropped, for the log after the commit.
#[derive(Debug, Default)]
pub(crate) struct Dropped {
    /// The dropped jobs, oldest first.
    pub(crate) jobs: Vec<Job>,
    /// The limit of the instance.
    limit: u32,
    /// `true` when the trim recorded the notice of the full queue.
    noticed: bool,
}

impl Dropped {
    /// Logs each dropped job and the notice of the full queue. Call it after the commit.
    pub(crate) fn log(&self) {
        for job in &self.jobs {
            tracing::info!(event = "job.dropped", job = %job.id, pipeline = %job.pipeline_id);
        }
        if let (true, Some(job)) = (self.noticed, self.jobs.first()) {
            let (pipeline, limit) = (job.pipeline_id, self.limit);
            tracing::warn!(event = "pipeline.queue_full", %pipeline, limit);
        }
    }
}

/// Drops the oldest jobs of a pipeline that wait for an agent past the limit of the instance, in
/// the transaction of the caller, and records their reports. The first drop of each hour tells
/// the owners and records a row of the activity feed. A limit of 0 drops nothing.
pub(crate) async fn trim(tx: &mut Tx<'_>, pipeline: PipelineId) -> Result<Dropped, Error> {
    // Read the limit, and wait for the lock of the queue of the pipeline.
    let limit = settings::pending_jobs_limit(tx).await?;
    if limit == 0 {
        return Ok(Dropped::default());
    }
    queue::lock(tx, pipeline).await?;

    // Cancel each job past the limit, and record its report.
    let mut dropped = Vec::new();
    for id in queue::past_limit(tx, pipeline, limit, BATCH).await? {
        let Some(mut job) = jobs::find(tx, id, true).await? else {
            continue;
        };
        if !job.drop_from_queue(now()) {
            continue;
        }
        jobs::save(tx, &mut job).await?;
        changed::job_changed(tx, &job).await?;
        dropped.push(job);
    }

    // Tell the owners, at most one time each hour for one pipeline.
    let noticed = match dropped.first() {
        Some(job) => notice(tx, job, limit).await?,
        None => false,
    };
    Ok(Dropped {
        jobs: dropped,
        limit,
        noticed,
    })
}

/// Records the fact of the full queue of the pipeline of a dropped job and its row of the activity
/// feed, if the pipeline has no such fact in this hour. Returns `true` for a new fact.
async fn notice(tx: &mut Tx<'_>, job: &Job, limit: u32) -> Result<bool, Error> {
    let name = queue::pipeline_name(tx, job.pipeline_id).await?;
    let name = name.unwrap_or_default();
    let (kind, pipeline) = (kinds::PIPELINE_QUEUE_FULL, job.pipeline_id);
    let hour = OffsetDateTime::now_utc().unix_timestamp() / 3600;
    let fact = Event::new(kind)
        .subject(PIPELINE, pipeline)
        .workspace(job.workspace_id)
        .project(job.project_id)
        .param("pipeline", name.clone())
        .param("pipeline_id", pipeline.to_string())
        .param("limit", limit.to_string())
        .group(format!("{kind}:{pipeline}"))
        .dedupe(format!("{kind}:{pipeline}:{hour}"));
    if !notifications::emit(tx, fact).await? {
        return Ok(false);
    }
    activity::queue_full(tx, job, &name, limit).await?;
    Ok(true)
}

/// Trims the pipelines with more jobs that wait for an agent than the limit, at most 20 of them
/// and 50 jobs of each one: an old queue, or a queue over a lower limit. Returns the number of
/// dropped jobs.
pub(crate) async fn sweep(pool: &PgPool) -> Result<usize, Error> {
    // Find the pipelines over the limit.
    let mut tx = pool.begin().await?;
    let limit = settings::pending_jobs_limit(&mut tx).await?;
    let pipelines = match limit {
        0 => Vec::new(),
        _ => queue::over_limit(&mut tx, limit, PIPELINES).await?,
    };
    tx.commit().await?;

    // Trim each one in its own transaction.
    let mut count = 0;
    for pipeline in pipelines {
        let mut tx = pool.begin().await?;
        let dropped = trim(&mut tx, pipeline).await?;
        tx.commit().await?;
        dropped.log();
        count += dropped.jobs.len();
    }
    Ok(count)
}

/// Deletes the dropped jobs that ended more than 24 hours ago, at most 500 of them, when no report
/// of the job waits to go to its provider. Returns the number of jobs.
pub(crate) async fn purge(pool: &PgPool) -> Result<u64, Error> {
    let before = OffsetDateTime::now_utc() - RETENTION;
    let mut tx = pool.begin().await?;
    let count = queue::purge_dropped(&mut tx, before, PURGE_BATCH).await?;
    tx.commit().await?;
    if count > 0 {
        tracing::info!(event = "jobs.purged", count);
    }
    Ok(count)
}

/// Returns `true` when a job of a trigger waits for an agent.
pub(crate) async fn trigger_waits(pool: &PgPool, trigger: TriggerId) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    let waits = queue::trigger_waits(&mut tx, trigger).await?;
    tx.commit().await?;
    Ok(waits)
}
