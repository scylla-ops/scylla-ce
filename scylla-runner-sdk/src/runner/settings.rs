//! The settings of a running runner.

use std::path::PathBuf;
use std::time::Duration;

/// The cleanup limit by default.
const CLEANUP_LIMIT: Duration = Duration::from_secs(10);

/// How the runner runs its jobs.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Settings {
    /// The folder that holds a work folder for each job.
    pub workspace_root: PathBuf,
    /// The largest number of jobs at the same time.
    pub capacity: u32,
    /// `true` keeps the work folder of a job after its end.
    pub keep_workspace: bool,
    /// The age at which the runner closes a stream and opens a new one, or `None` to learn it from
    /// the streams that a proxy cuts.
    pub stream_life: Option<Duration>,
    /// The time of the cleanup calls of a job after a cancel, and the wait for the jobs at a stop
    /// of the runner. At the limit, the runner drops the calls.
    pub cleanup_limit: Duration,
}

impl Settings {
    /// Makes the settings with this folder of the work folders: one job at a time, no kept work
    /// folder, a stream life learned from the proxy, and a cleanup limit of 10 seconds.
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            workspace_root: workspace_root.into(),
            capacity: 1,
            keep_workspace: false,
            stream_life: None,
            cleanup_limit: CLEANUP_LIMIT,
        }
    }
}
