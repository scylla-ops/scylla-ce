//! The pipelines of a project: a graph of nodes that a job runs on a runner.

mod graph;
mod layout;
mod links;
mod mixed;
mod needs;
mod nodes;
mod summaries;
mod switch;
#[cfg(test)]
mod tests;

pub use graph::Nodes;
pub use layout::{PipelineLayout, Position};
pub use links::{check_links, FragmentLink};
pub use mixed::GitEventsOptIn;
pub use needs::{Need, NodeId, PortName};
pub use nodes::{env_name, EnvValue, EnvVar, Node, NodeError, Runtime, Shell, Step};
pub use summaries::{
    ListSummaries, NextFire, PipelineSummary, RecentJob, SummaryOrder, SummaryPage, TriggerType,
    DEFAULT_RUNS, MAX_FILTER_IDS, MAX_RUNS,
};
pub use switch::{Case, Combinator, Operand, Rule, Switch, Test};
use time::OffsetDateTime;

use crate::identity::actors::{Actor, ActorId};
use crate::identity::runners::RunnerLabels;
use crate::integrations::links::PipelineSource;
use crate::projects::pipeline_files::CheckoutSettings;
use crate::projects::{Project, ProjectId};
use crate::tenancy::workspaces::{Workspace, WorkspaceId};
use crate::{Id, Name, Page, PageRequest, ResourceKind};

/// The kind of a pipeline, for the hooks.
pub const KIND: ResourceKind = ResourceKind::new("pipeline");

/// The id of a pipeline.
pub type PipelineId = Id<Pipeline>;

/// The display name of a pipeline.
pub type PipelineName = Name;

/// A pipeline, as the store returns it.
#[derive(Clone, Debug)]
pub struct Pipeline {
    /// The id.
    pub id: PipelineId,
    /// The project of the pipeline.
    pub project_id: ProjectId,
    /// The workspace of the project.
    pub workspace_id: WorkspaceId,
    /// The actor that created the pipeline.
    pub created_by: ActorId,
    /// The display name.
    pub name: String,
    /// The nodes.
    pub nodes: Vec<Node>,
    /// How the runner gets the code of a job with a source, before the first node.
    pub checkout: CheckoutSettings,
    /// The labels that the runner of a job must have.
    pub runner_labels: RunnerLabels,
    /// The version: 1 at the creation, and one more at each change.
    pub version: i64,
    /// The creation time.
    pub created_at: OffsetDateTime,
    /// The time of the last change.
    pub updated_at: OffsetDateTime,
    /// Where the pipeline comes from: the editor, or a file of the linked repository.
    pub source: PipelineSource,
    /// The file of a file pipeline on the default branch, or `None` for an editor pipeline.
    pub file: Option<FileOrigin>,
    /// The time when the pipeline stopped: an editor pipeline when its project moved to the
    /// files, a file pipeline when its project moved back to the editor. `None` while it is
    /// active.
    pub archived_at: Option<OffsetDateTime>,
    /// The blocks that link a version of a fragment of the library.
    pub fragment_links: Vec<FragmentLink>,
    /// The time when a file of the default branch took the key of this editor pipeline.
    pub key_taken_at: Option<OffsetDateTime>,
    /// The opt-in of an admin for the Git events of this editor pipeline in a project of files.
    pub git_events: Option<GitEventsOptIn>,
}

/// The file of a file pipeline on the default branch of the linked repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileOrigin {
    /// The key: `pipeline`, or the name of the file with no extension.
    pub key: String,
    /// The path, for example `.scylla/pipelines/build.toml`.
    pub path: String,
    /// The number of errors of the file.
    pub errors: u32,
    /// The time when the file left the default branch, or `None` while it is there.
    pub removed_at: Option<OffsetDateTime>,
}

/// The input of a pipeline creation.
#[derive(Clone, Debug)]
pub struct NewPipeline {
    /// The project.
    pub project_id: ProjectId,
    /// The actor that creates the pipeline.
    pub created_by: ActorId,
    /// The display name.
    pub name: PipelineName,
    /// The checked nodes.
    pub nodes: Nodes,
    /// The places of the new nodes.
    pub layout: PipelineLayout,
    /// How the runner gets the code of a job with a source, before the first node.
    pub checkout: CheckoutSettings,
    /// The labels that the runner of a job must have.
    pub runner_labels: RunnerLabels,
    /// The blocks that link a version of a fragment, checked against the nodes.
    pub fragment_links: Vec<FragmentLink>,
}

/// A change of a pipeline. A field that is `None` does not change. The change passes only if
/// the pipeline still has the version that the client read.
#[derive(Clone, Debug)]
pub struct PipelineChange {
    /// The version that the client read.
    pub version: i64,
    /// The new display name.
    pub name: Option<PipelineName>,
    /// The new nodes: they replace all the nodes.
    pub nodes: Option<Nodes>,
    /// The places to save with the change. An empty layout saves nothing.
    pub layout: PipelineLayout,
    /// The new checkout settings.
    pub checkout: Option<CheckoutSettings>,
    /// The new labels that the runner of a job must have: they replace all the labels.
    pub runner_labels: Option<RunnerLabels>,
    /// The new fragment links: they replace all the links.
    pub fragment_links: Option<Vec<FragmentLink>>,
}

/// Where a pipeline list looks.
#[derive(Clone, Copy, Debug)]
pub enum PipelineScope {
    /// The pipelines of one project.
    Project(ProjectId),
    /// The pipelines of each project of a workspace.
    Workspace(WorkspaceId),
}

/// The input of a pipeline list.
#[derive(Clone, Copy, Debug)]
pub struct ListPipelines {
    /// Where to look.
    pub scope: PipelineScope,
    /// The page to return, oldest first.
    pub page: PageRequest<PipelineId>,
}

/// One page of pipelines.
pub type PipelinePage = Page<Pipeline, PipelineId>;

crate::authz! {
    /// The routes of the pipelines and of their jobs on a project, and the role of the runners of
    /// this project only.
    extend Project as PipelineAccess {
        /// A runner that runs the jobs of this project only.
        relation runner: Actor;
        /// The runners get the jobs of this project. It is not a route.
        permission run_jobs = runner;
        /// The route `CreatePipeline`, in this project.
        permission create_pipeline = edit;
        /// The route `GetPipeline`, on each pipeline of this project.
        permission get_pipeline = view;
        /// The route `UpdatePipeline`, on each pipeline of this project.
        permission update_pipeline = edit;
        /// The route `SavePipelineLayout`, on each pipeline of this project.
        permission save_pipeline_layout = edit;
        /// The route `DeletePipeline`, on each pipeline of this project.
        permission delete_pipeline = edit;
        /// The route `ListProjectPipelines`: the pipelines of this project.
        permission list_project_pipelines = view;
        /// The route `RunPipeline`, on each pipeline of this project.
        permission run_pipeline = edit;
        /// The route `GetJob`, on each job of this project.
        permission get_job = view;
        /// The route `CancelJob`, on each job of this project.
        permission cancel_job = edit;
        /// The route `DeleteJob`, on each job of this project.
        permission delete_job = edit;
        /// The route `RerunJob`, on each job of this project.
        permission rerun_job = edit;
        /// The route `ListPipelineJobs`, on each pipeline of this project.
        permission list_pipeline_jobs = view;
        /// The route `ListWorkspaceJobs`: the jobs of this project are in the list.
        permission list_workspace_jobs = view;
        /// The route `TailJobLogs`, on each job of this project.
        permission tail_job_logs = view;
        /// The route `SetPipelineSource`, on this project.
        permission set_pipeline_source = edit;
        /// The route `ApproveJob`, on each job of this project.
        permission approve_job = edit;
        /// The route `RejectJob`, on each job of this project.
        permission reject_job = edit;
        /// The route `ListJobReports`, on each job of this project.
        permission list_job_reports = view;
        /// The route `RetryJobReport`, on each job of this project.
        permission retry_job_report = edit;
        /// The route `ValidatePipelineFile`, in this project.
        permission validate_pipeline_file = view;
        /// The route `ExportPipeline`, on each pipeline of this project.
        permission export_pipeline = view;
        /// The route `GetFilePipeline`, on each pipeline of this project.
        permission get_file_pipeline = view;
        /// The route `ListPipelineFiles`, in this project.
        permission list_pipeline_files = view;
        /// The route `ListPipelineSummaries`: the pipelines of this project are in the list.
        permission list_pipeline_summaries = view;
        /// The route `GetJobStats`: the jobs of this project are in the figures.
        permission get_job_stats = view;
        /// The route `SetPipelineGitEvents`: no role of the project gives it.
        permission set_pipeline_git_events = nil;
    }

    /// The routes of the pipelines and of their jobs on a workspace, and the role of the runners.
    extend Workspace as PipelineHolder {
        /// A runner that runs the jobs of this workspace.
        relation runner: Actor;
        /// The runners get the jobs of this workspace. It is not a route.
        permission run_jobs = runner;
        /// The route `CreatePipeline`, in each project of this workspace.
        permission create_pipeline = work;
        /// The route `GetPipeline`, in each project of this workspace.
        permission get_pipeline = read;
        /// The route `UpdatePipeline`, in each project of this workspace.
        permission update_pipeline = work;
        /// The route `SavePipelineLayout`, in each project of this workspace.
        permission save_pipeline_layout = work;
        /// The route `DeletePipeline`, in each project of this workspace.
        permission delete_pipeline = work;
        /// The route `ListProjectPipelines`, for each project of this workspace.
        permission list_project_pipelines = read;
        /// The route `ListWorkspacePipelines`: the pipelines of this workspace.
        permission list_workspace_pipelines = read;
        /// The route `RunPipeline`, in each project of this workspace.
        permission run_pipeline = work;
        /// The route `GetJob`, in each project of this workspace.
        permission get_job = read;
        /// The route `CancelJob`, in each project of this workspace.
        permission cancel_job = work;
        /// The route `DeleteJob`, in each project of this workspace.
        permission delete_job = work;
        /// The route `RerunJob`, in each project of this workspace.
        permission rerun_job = work;
        /// The route `ListPipelineJobs`, in each project of this workspace.
        permission list_pipeline_jobs = read;
        /// The route `ListWorkspaceJobs`: the jobs of each project of this workspace are in the
        /// list.
        permission list_workspace_jobs = read;
        /// The route `TailJobLogs`, in each project of this workspace.
        permission tail_job_logs = read;
        /// The route `SetPipelineSource`, in each project of this workspace.
        permission set_pipeline_source = work;
        /// The route `ApproveJob`, in each project of this workspace.
        permission approve_job = work;
        /// The route `RejectJob`, in each project of this workspace.
        permission reject_job = work;
        /// The route `ListJobReports`, in each project of this workspace.
        permission list_job_reports = read;
        /// The route `RetryJobReport`, in each project of this workspace.
        permission retry_job_report = work;
        /// The route `ValidatePipelineFile`, in each project of this workspace.
        permission validate_pipeline_file = read;
        /// The route `ExportPipeline`, in each project of this workspace.
        permission export_pipeline = read;
        /// The route `GetFilePipeline`, in each project of this workspace.
        permission get_file_pipeline = read;
        /// The route `ListPipelineFiles`, in each project of this workspace.
        permission list_pipeline_files = read;
        /// The route `ListPipelineSummaries`: the pipelines of this workspace are in the list.
        permission list_pipeline_summaries = read;
        /// The route `GetJobStats`: the jobs of each project of this workspace are in the
        /// figures.
        permission get_job_stats = read;
        /// The route `SetPipelineGitEvents`, on each pipeline of this workspace.
        permission set_pipeline_git_events = manage;
    }

    /// The routes of the pipelines and of their jobs on the caller itself: a list shows only what
    /// the caller can see.
    extend Actor as PipelineCaller {
        /// The route `ListPipelineSummaries`: each caller lists the pipelines that it can see.
        permission list_pipeline_summaries = nil;
        /// The route `ListWorkspaceJobs`: each caller lists the jobs that it can see.
        permission list_workspace_jobs = nil;
        /// The route `GetJobStats`: each caller counts the jobs that it can see.
        permission get_job_stats = nil;
    }
}
