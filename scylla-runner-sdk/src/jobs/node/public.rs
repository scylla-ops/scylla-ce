//! The public node of a run node of the dispatch, and the check of its work folder.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use scylla_proto::agents::v1::{dispatch_node, DispatchNode};
use scylla_proto::pipelines::v1::Shell as ProtoShell;

use crate::extend::{EnvVar, Node, Shell, Step};

/// Makes the public node of a run node of the dispatch.
pub(super) fn public(node: &DispatchNode) -> Node {
    let step = match &node.step {
        Some(dispatch_node::Step::Exec(exec)) => Step::Program {
            argv: exec.argv.clone(),
        },
        Some(dispatch_node::Step::Script(script)) => Step::Script {
            shell: match script.shell() {
                ProtoShell::Bash => Shell::Bash,
                ProtoShell::Sh | ProtoShell::Unspecified => Shell::Sh,
            },
            source: script.source.clone(),
        },
        _ => Step::Program { argv: Vec::new() },
    };
    Node {
        id: node.id.clone(),
        step,
        env: node
            .env
            .iter()
            .map(|var| EnvVar::new(&var.name, &var.value, var.masked))
            .collect(),
        working_dir: PathBuf::from(&node.working_dir),
        image: node
            .container
            .as_ref()
            .map(|container| container.image.clone()),
        timeout: Duration::from_secs(u64::from(node.timeout_seconds.max(1))),
    }
}

/// Returns a relative work folder with no `.` and no `..`, or `None` if it goes out of the folder
/// of the job.
pub(super) fn inside(path: &Path) -> Option<PathBuf> {
    let mut inside = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => inside.push(part),
            Component::CurDir => {}
            Component::ParentDir if inside.pop() => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(inside)
}

#[cfg(test)]
mod tests {
    //! Unit tests of the check of a work folder.

    use std::path::{Path, PathBuf};

    use super::inside;

    /// A folder in the job stays, and a folder out of the job is refused.
    #[test]
    fn a_work_folder_stays_in_the_job() {
        // given
        let paths = ["", "app/./src", "app/../lib", "..", "app/../..", "/etc"];

        // when
        let checked: Vec<_> = paths.iter().map(|path| inside(Path::new(path))).collect();

        // then
        assert_eq!(
            checked,
            vec![
                Some(PathBuf::new()),
                Some(PathBuf::from("app/src")),
                Some(PathBuf::from("lib")),
                None,
                None,
                None,
            ]
        );
    }
}
