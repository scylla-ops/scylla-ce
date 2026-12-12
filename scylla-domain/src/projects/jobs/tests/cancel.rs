//! Unit tests of a job that the server drops because the queue of its pipeline is full.

use time::OffsetDateTime;

use super::job;
use crate::identity::apps::AppId;
use crate::projects::jobs::{CancelReason, JobStatus, NodeStatus, QUEUE_FULL_ERROR};

/// A job of the pool is cancelled with the reason and the error of a full queue, and each of its
/// nodes is cancelled.
#[test]
fn a_job_of_the_pool_drops_from_the_queue() {
    // given
    let mut job = job();
    let now = OffsetDateTime::now_utc();

    // when
    let dropped = job.drop_from_queue(now);

    // then
    assert!(dropped);
    assert_eq!(job.status, JobStatus::Cancelled);
    assert_eq!(job.cancel_reason, Some(CancelReason::QueueFull));
    assert_eq!(job.error.as_deref(), Some(QUEUE_FULL_ERROR));
    assert_eq!(job.finished_at, Some(now));
    assert!(job
        .runs
        .iter()
        .all(|run| run.status == NodeStatus::Cancelled));
    assert_eq!(CancelReason::QueueFull.code(), "QUEUE_FULL");
}

/// A job that a runner took, a job that waits for an approval and a job that ended stay as they
/// are.
#[test]
fn a_job_out_of_the_pool_does_not_drop() {
    // given
    let now = OffsetDateTime::now_utc();
    let mut taken = job();
    taken.runner_id = Some(AppId::generate());
    let mut waiting = job();
    waiting.status = JobStatus::AwaitingApproval;
    let mut ended = job();
    ended.end(JobStatus::Completed, None, now);

    // when
    let dropped = [&mut taken, &mut waiting, &mut ended].map(|job| job.drop_from_queue(now));

    // then
    assert_eq!(dropped, [false, false, false]);
    assert_eq!(taken.status, JobStatus::Pending);
    assert_eq!(waiting.status, JobStatus::AwaitingApproval);
    assert!([taken, waiting, ended]
        .iter()
        .all(|job| job.cancel_reason.is_none()));
}
