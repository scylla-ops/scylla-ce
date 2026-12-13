//! The job stats of the runners, for their screens: the ends of their jobs on each day of a
//! period, and their durations.

use scylla_domain::identity::apps::AppId;
use scylla_domain::projects::jobs::{Outcomes, RunnerStats, StatsPeriod};
use scylla_domain::tenancy::workspaces::WorkspaceId;
use sqlx::PgPool;
use time::OffsetDateTime;

use super::store::stats;
use crate::Error;

/// Returns the stats of a runner of a workspace for a period. A runner with no job gets stats
/// with each count at 0.
pub(crate) async fn of_runner(
    pool: &PgPool,
    workspace: WorkspaceId,
    runner: AppId,
    period: StatsPeriod,
) -> Result<RunnerStats, Error> {
    let found = collect(pool, workspace, Some(runner), period).await?.pop();
    Ok(found.unwrap_or_else(|| RunnerStats {
        runner_id: runner,
        outcomes: Outcomes::default(),
        median_duration: None,
        p95_duration: None,
        days: period.days(&[]),
    }))
}

/// Returns the stats of the recent days of each runner of a workspace with a job in these days,
/// in the order of their ids.
pub(crate) async fn of_workspace(
    pool: &PgPool,
    workspace: WorkspaceId,
) -> Result<Vec<RunnerStats>, Error> {
    let period = StatsPeriod::recent(OffsetDateTime::now_utc());
    collect(pool, workspace, None, period).await
}

/// Reads the totals and the days of the runners in one transaction, and puts them together.
async fn collect(
    pool: &PgPool,
    workspace: WorkspaceId,
    runner: Option<AppId>,
    period: StatsPeriod,
) -> Result<Vec<RunnerStats>, Error> {
    let mut tx = pool.begin().await?;
    let totals = stats::totals(&mut tx, workspace, runner, period).await?;
    let days = stats::days(&mut tx, workspace, runner, period).await?;
    tx.commit().await?;
    Ok(totals
        .into_iter()
        .map(|totals| {
            let busy: Vec<_> = days
                .iter()
                .filter(|(id, _)| *id == totals.runner_id)
                .map(|(_, day)| *day)
                .collect();
            RunnerStats {
                runner_id: totals.runner_id,
                outcomes: totals.outcomes,
                median_duration: totals.median,
                p95_duration: totals.p95,
                days: period.days(&busy),
            }
        })
        .collect())
}
