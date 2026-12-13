//! The jobs: one run of a pipeline on a runner, with a snapshot of its nodes and the state of
//! each node.

mod cancel;
mod figures;
mod git;
mod list;
mod logs;
mod origin;
mod start;
mod state;
mod stats;
#[cfg(test)]
mod tests;

pub use cancel::{CancelReason, QUEUE_FULL_ERROR};
pub use figures::{
    buckets, top, Bucket, Figures, FiguresPeriod, FiguresQuery, Group, GroupBy, GroupKey,
    GroupOrder, JobFigures, DEFAULT_GROUPS, MAX_BUCKETS, MAX_FIGURES_DAYS, MAX_GROUPS,
};
pub use git::{CheckoutRun, JobApproval, PipelineFileRef};
pub use list::{JobFilter, JobPage, JobScope, ListJobs, WorkspaceJobs, MAX_LIST_IDS};
pub use logs::{LogBatch, LogBatchId, LogLine, LogStream, RUNNER_NODE};
pub use origin::JobOrigin;
pub use start::{RerunOrigin, StartJob, INVALID_FILE};
pub use state::{JobEvent, NodeRun};
pub use stats::{DayOutcomes, Outcomes, RunnerStats, StatsPeriod, MAX_STATS_DAYS, STATS_DAYS};
use time::OffsetDateTime;

use crate::identity::actors::ActorId;
use crate::identity::apps::AppId;
use crate::identity::runners::RunnerLabels;
use crate::integrations::sources::JobSource;
use crate::projects::pipeline_files::{CheckoutSettings, FileError};
use crate::projects::pipelines::{Node, PipelineId, PortName, Runtime, Step};
use crate::projects::ProjectId;
use crate::tenancy::workspaces::WorkspaceId;
use crate::{Id, ResourceKind};

/// The kind of a job, for the hooks.
pub const KIND: ResourceKind = ResourceKind::new("job");

/// The id of a job.
pub type JobId = Id<Job>;

/// The longest error text that a job or a node keeps, in characters.
pub const MAX_ERROR: usize = 4096;

/// The state of a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobStatus {
    /// A job from a fork waits for an editor of the project to approve or reject it. No runner
    /// gets it.
    AwaitingApproval,
    /// The job waits for a runner, or for the start of its runner.
    Pending,
    /// The runner runs the job.
    Running,
    /// Each node completed or was skipped.
    Completed,
    /// A node failed, or the dispatch failed.
    Failed,
    /// A person cancelled the job, or the server dropped it from a full queue.
    Cancelled,
    /// The runner of the running job went away.
    Orphaned,
}

impl JobStatus {
    /// Returns the name of the state, as the database keeps it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AwaitingApproval => "awaiting_approval",
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Orphaned => "orphaned",
        }
    }

    /// Reads the name of a state.
    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::AwaitingApproval,
            Self::Pending,
            Self::Running,
            Self::Completed,
            Self::Failed,
            Self::Cancelled,
            Self::Orphaned,
        ]
        .into_iter()
        .find(|status| status.as_str() == name)
    }

    /// Returns `true` for a state that does not change again.
    pub fn is_final(self) -> bool {
        !matches!(self, Self::AwaitingApproval | Self::Pending | Self::Running)
    }
}

/// The state of a node in a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeStatus {
    /// The node waits for its needs.
    Pending,
    /// The node runs.
    Running,
    /// The node completed.
    Completed,
    /// The node failed after its last attempt.
    Failed,
    /// The node did not run: a node failed, or a need of the node did not open.
    Skipped,
    /// The job ended before the node ended.
    Cancelled,
}

impl NodeStatus {
    /// Returns the name of the state.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Cancelled => "cancelled",
        }
    }

    /// Reads the name of a state.
    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Pending,
            Self::Running,
            Self::Completed,
            Self::Failed,
            Self::Skipped,
            Self::Cancelled,
        ]
        .into_iter()
        .find(|status| status.as_str() == name)
    }

    /// Returns `true` for a state that does not change again.
    pub fn is_final(self) -> bool {
        !matches!(self, Self::Pending | Self::Running)
    }
}

/// A job, as the store returns it.
#[derive(Clone, Debug)]
pub struct Job {
    /// The id.
    pub id: JobId,
    /// The pipeline.
    pub pipeline_id: PipelineId,
    /// The project of the pipeline.
    pub project_id: ProjectId,
    /// The workspace of the project.
    pub workspace_id: WorkspaceId,
    /// The actor that started the job.
    pub created_by: ActorId,
    /// The job that this job runs again, if it is a rerun.
    pub rerun_of: Option<JobId>,
    /// The trigger that started the job, if a trigger did.
    pub trigger_id: Option<crate::projects::triggers::TriggerId>,
    /// What started the job.
    pub origin: JobOrigin,
    /// The state.
    pub status: JobStatus,
    /// The nodes of the pipeline at the start of the job.
    pub nodes: Vec<Node>,
    /// The state of each node, in the order of the nodes.
    pub runs: Vec<NodeRun>,
    /// The runner of the job, once the server placed it.
    pub runner_id: Option<AppId>,
    /// The error of a failed job.
    pub error: Option<String>,
    /// The version: one more at each change.
    pub version: i64,
    /// The creation time.
    pub created_at: OffsetDateTime,
    /// The start on the runner.
    pub started_at: Option<OffsetDateTime>,
    /// The end.
    pub finished_at: Option<OffsetDateTime>,
    /// The commit and the event of the job, or `None` for a job with no source.
    pub source: Option<JobSource>,
    /// The approval of a job from a fork, or `None` for another job.
    pub approval: Option<JobApproval>,
    /// The pipeline file of a job of a file pipeline, or `None` for an editor pipeline.
    pub pipeline_file: Option<PipelineFileRef>,
    /// The errors of an invalid pipeline file. The job failed with no node.
    pub file_errors: Vec<FileError>,
    /// The checkout of the code before the first node, or `None` for a job with no checkout.
    pub checkout: Option<CheckoutRun>,
    /// The labels that the runner of the job must have, from its pipeline at the creation.
    pub runner_labels: RunnerLabels,
    /// Why the server cancelled the job, or `None` for another job.
    pub cancel_reason: Option<CancelReason>,
}

/// The input of a job creation: a run or a rerun.
#[derive(Clone, Debug)]
pub struct NewJob {
    /// The pipeline.
    pub pipeline_id: PipelineId,
    /// The project of the pipeline.
    pub project_id: ProjectId,
    /// The workspace of the project.
    pub workspace_id: WorkspaceId,
    /// The actor that starts the job.
    pub created_by: ActorId,
    /// The job that this job runs again.
    pub rerun_of: Option<JobId>,
    /// The trigger that starts the job.
    pub trigger_id: Option<crate::projects::triggers::TriggerId>,
    /// What starts the job.
    pub origin: JobOrigin,
    /// The nodes to run.
    pub nodes: Vec<Node>,
    /// The commit and the event of the job.
    pub source: Option<JobSource>,
    /// `true` for a job that waits for an approval before a runner gets it.
    pub awaiting: bool,
    /// The pipeline file of a job of a file pipeline.
    pub pipeline_file: Option<PipelineFileRef>,
    /// The errors of an invalid pipeline file: the job fails at its creation.
    pub file_errors: Vec<FileError>,
    /// The checkout of the code before the first node, or `None` for a job with no checkout.
    pub checkout: Option<CheckoutSettings>,
    /// The labels that the runner of the job must have.
    pub runner_labels: RunnerLabels,
}

impl NewJob {
    /// Returns the state of the new job: failed for an invalid pipeline file, awaiting approval,
    /// or pending.
    pub fn status(&self) -> JobStatus {
        if !self.file_errors.is_empty() {
            JobStatus::Failed
        } else if self.awaiting {
            JobStatus::AwaitingApproval
        } else {
            JobStatus::Pending
        }
    }
}

/// The jobs that a runner may take.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RunScope {
    /// No job: the runner has no role `runner`.
    #[default]
    Nothing,
    /// The jobs of each project of its workspace.
    Workspace,
    /// The jobs of these projects only.
    Projects(Vec<ProjectId>),
}

/// Returns `true` if one of the nodes runs in a container: only a runner with a container runtime
/// gets the job.
pub fn needs_container(nodes: &[Node]) -> bool {
    nodes
        .iter()
        .any(|node| !matches!(node.runtime, Runtime::Process))
}

/// Returns `true` if one of the nodes is a switch or a merge, or has an `error` need: only an
/// runner that runs the conditional nodes gets the job.
pub fn needs_conditions(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| {
        matches!(node.step, Step::Switch(_) | Step::Merge)
            || node.needs.iter().any(|need| {
                need.port
                    .as_ref()
                    .is_some_and(|port| port.as_str() == PortName::ERROR)
            })
    })
}

/// Keeps at most `MAX_ERROR` characters of an error text.
pub fn error_text(text: &str) -> String {
    text.chars().take(MAX_ERROR).collect()
}
