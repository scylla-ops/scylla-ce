//! Compiles the public protos, or copies the bundle of the package, and gives the folder of the
//! protos to dependents as `DEP_SCYLLA_PROTO_INCLUDE`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// The proto files, relative to the `proto` folder.
const PROTOS: &[&str] = &[
    "scylla/activity/v1/activity.proto",
    "scylla/activity/v1/activity_service.proto",
    "scylla/access/v1/access_service.proto",
    "scylla/access/v1/role_service.proto",
    "scylla/accounts/v1/account_service.proto",
    "scylla/accounts/v1/personal_token_service.proto",
    "scylla/accounts/v1/profile_service.proto",
    "scylla/accounts/v1/user.proto",
    "scylla/accounts/v1/user_admin_service.proto",
    "scylla/accounts/v1/user_state_service.proto",
    "scylla/agents/v1/agent_service.proto",
    "scylla/agents/v1/agent_stats.proto",
    "scylla/apps/v1/app.proto",
    "scylla/apps/v1/app_service.proto",
    "scylla/apps/v1/assertion.proto",
    "scylla/auth/v1/api_token.proto",
    "scylla/auth/v1/token_service.proto",
    "scylla/capabilities/v1/capability_service.proto",
    "scylla/common/v1/icon.proto",
    "scylla/common/v1/id.proto",
    "scylla/common/v1/page.proto",
    "scylla/dashboards/v1/attention.proto",
    "scylla/dashboards/v1/dashboard.proto",
    "scylla/dashboards/v1/dashboard_service.proto",
    "scylla/integrations/v1/delivery_stats.proto",
    "scylla/integrations/v1/merge_block_service.proto",
    "scylla/integrations/v1/repository_service.proto",
    "scylla/integrations/v1/vcs.proto",
    "scylla/integrations/v1/vcs_connection_service.proto",
    "scylla/integrations/v1/vcs_report_service.proto",
    "scylla/library/v1/fragment.proto",
    "scylla/library/v1/fragment_service.proto",
    "scylla/notifications/v1/notification_service.proto",
    "scylla/pipelines/v1/job.proto",
    "scylla/pipelines/v1/job_service.proto",
    "scylla/pipelines/v1/job_stats.proto",
    "scylla/pipelines/v1/pipeline.proto",
    "scylla/pipelines/v1/pipeline_file.proto",
    "scylla/pipelines/v1/pipeline_service.proto",
    "scylla/pipelines/v1/pipeline_summary.proto",
    "scylla/pipelines/v1/source.proto",
    "scylla/pipelines/v1/trigger.proto",
    "scylla/pipelines/v1/trigger_fire.proto",
    "scylla/pipelines/v1/trigger_service.proto",
    "scylla/pipelines/v1/trigger_summary.proto",
    "scylla/platform/v1/consent_service.proto",
    "scylla/platform/v1/legal_service.proto",
    "scylla/platform/v1/mail_settings_service.proto",
    "scylla/platform/v1/settings_service.proto",
    "scylla/platform/v1/vcs_app_service.proto",
    "scylla/projects/v1/project.proto",
    "scylla/projects/v1/project_group.proto",
    "scylla/projects/v1/project_group_service.proto",
    "scylla/projects/v1/project_service.proto",
    "scylla/projects/v1/secret.proto",
    "scylla/projects/v1/secret_service.proto",
    "scylla/workspaces/v1/invitation_service.proto",
    "scylla/workspaces/v1/workspace.proto",
    "scylla/workspaces/v1/workspace_service.proto",
];

/// Compiles the protos of the `proto` folder in the workspace. Out of the workspace, copies the
/// code, the descriptors and the protos of the bundle that `scripts/publish-crates.sh` makes. Then
/// prints the include folder for the dependent build scripts.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let out = PathBuf::from(env::var("OUT_DIR")?);
    let root = manifest.join("..").join("proto");
    let include = if root.join("scylla").is_dir() {
        compile(&root, &out)?;
        root
    } else {
        copy_bundle(&manifest.join("bundle"), &out)?
    };
    println!("cargo::metadata=include={}", include.display());
    Ok(())
}

/// Compiles the protos of `root` into `out`. Runs again when a file of `root` changes: the folder
/// is outside the package.
fn compile(root: &Path, out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed={}", root.display());
    let files: Vec<PathBuf> = PROTOS.iter().map(|file| root.join(file)).collect();
    tonic_prost_build::configure()
        .file_descriptor_set_path(out.join("scylla_descriptors.bin"))
        .compile_protos(&files, &[root.to_path_buf()])?;
    Ok(())
}

/// Copies each file of `bundle/out` into `out`, and returns the folder of the protos of the bundle.
fn copy_bundle(bundle: &Path, out: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed={}", bundle.display());
    let files = bundle.join("out");
    let entries = fs::read_dir(&files).map_err(|error| {
        format!(
            "{}: {error}: the folder ../proto and the bundle are missing (package with scripts/publish-crates.sh)",
            files.display()
        )
    })?;
    for entry in entries {
        let entry = entry?;
        fs::copy(entry.path(), out.join(entry.file_name()))?;
    }
    Ok(bundle.join("proto"))
}
