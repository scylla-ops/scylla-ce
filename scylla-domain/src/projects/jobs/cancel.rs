//! Why the server cancelled a job: the queue of its pipeline was full.

use time::OffsetDateTime;

use super::{Job, JobStatus};
use crate::integrations::named;

/// The error of a job that the server dropped because the queue of its pipeline was full.
pub const QUEUE_FULL_ERROR: &str = "Dropped: the queue of the pipeline is full";

named! {
    /// Why the server cancelled a job, as the database keeps it.
    pub enum CancelReason {
        /// The pipeline had more jobs that wait for a runner than the limit of the instance, so
        /// the server dropped the oldest one.
        QueueFull = "queue_full",
    }
}

impl CancelReason {
    /// Returns the stable code of the reason in the API.
    pub fn code(self) -> &'static str {
        match self {
            Self::QueueFull => "QUEUE_FULL",
        }
    }
}

impl Job {
    /// Returns `true` for a job in the pool: it waits for a runner, and no runner took it.
    pub fn waits_in_pool(&self) -> bool {
        self.status == JobStatus::Pending && self.runner_id.is_none()
    }

    /// Drops a job of the pool because the queue of its pipeline is full: it is cancelled with
    /// the reason `QueueFull`. Another job does not change. Returns `true` if the job changed.
    pub fn drop_from_queue(&mut self, now: OffsetDateTime) -> bool {
        if !self.waits_in_pool() {
            return false;
        }
        self.end(JobStatus::Cancelled, Some(QUEUE_FULL_ERROR), now);
        self.cancel_reason = Some(CancelReason::QueueFull);
        true
    }
}
