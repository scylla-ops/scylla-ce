//! The machine of the runner, as its hello tells it.

use std::time::SystemTime;

use scylla_proto::apps::v1::Host;
use scylla_proto::version;

use super::machine::Machine;
use super::protocol::RUNNER_PROTOCOL;
use crate::jobs::{features, Git};
use crate::runner::{Runner, Settings};

/// Reads the facts of the machine, the container runtime of the executor, the features of the git
/// that it has, the start of the runner, and its program with its version and its suggested labels.
pub(super) fn host(
    runner: &Runner,
    settings: &Settings,
    git: Option<Git>,
    machine: &mut Machine,
    started_at: SystemTime,
) -> Host {
    let hostname = hostname().unwrap_or_else(|| "unknown".to_owned());
    let cpu_count = std::thread::available_parallelism()
        .map(|count| count.get() as u32)
        .unwrap_or(1);
    Host {
        version: version::text().to_owned(),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        hostname,
        cpu_count,
        memory_bytes: machine.memory(),
        capacity: settings.capacity,
        container_runtime: runner.container_runtime().unwrap_or_default().to_owned(),
        features: features(git),
        protocol: RUNNER_PROTOCOL,
        build: version::BUILD.to_owned(),
        started_at: Some(started_at.into()),
        program: runner.program().to_owned(),
        program_version: runner.version().to_owned(),
        suggested_labels: runner.suggested_labels().to_vec(),
    }
}

/// Returns the name of the machine, or `None` if it has no name.
pub(crate) fn hostname() -> Option<String> {
    let name = gethostname::gethostname();
    let name = name.to_string_lossy().trim().to_owned();
    (!name.is_empty()).then_some(name)
}
