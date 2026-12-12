//! The SQL of the jobs: the `jobs`, `job_sources` and `job_logs` tables, the jobs that the
//! runners hold, their busy slots, and the queue of each pipeline. Each function runs in the
//! transaction of the caller.

pub(crate) mod approvals;
pub(crate) mod figures;
pub(crate) mod holds;
pub(crate) mod jobs;
pub(crate) mod lists;
pub(crate) mod logs;
pub(crate) mod queue;
mod row;
pub(crate) mod slots;
pub(crate) mod sources;
pub(crate) mod stats;
