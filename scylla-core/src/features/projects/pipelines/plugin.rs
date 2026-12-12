//! The plugin of the pipelines and of their jobs.

use scylla_domain::projects::pipelines::{PipelineAccess, PipelineCaller, PipelineHolder};
use scylla_extension::{EditionBuilder, Plugin};

/// Adds the permission model of the pipelines and of the jobs, and the role `runner` of the
/// runners in a workspace and in a project. The services need the open streams of the runners, so
/// the server adds them. The tables come from the core migrations.
pub(crate) struct Pipelines;

impl Plugin for Pipelines {
    fn install(self, edition: EditionBuilder) -> EditionBuilder {
        edition
            .authz::<PipelineAccess>()
            .authz::<PipelineHolder>()
            .authz::<PipelineCaller>()
            .role(PipelineHolder::RUNNER)
            .role(PipelineAccess::RUNNER)
    }
}
