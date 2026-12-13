//! The paths and the variables of the command line: the container runtime, the folder of the
//! runner, and the fallbacks to the old variables and to the folder of an old install.

use std::path::{Path, PathBuf};

/// Reads the choice of a container runtime: `auto` or no value finds `docker`, then `podman`, in
/// the `PATH`, and `none` is no runtime.
pub(super) fn container_runtime(choice: &str) -> Option<String> {
    match choice {
        "none" => None,
        "auto" | "" => ["docker", "podman"]
            .into_iter()
            .find(|program| in_path(program))
            .map(str::to_owned),
        program => Some(program.to_owned()),
    }
}

/// Tells if a folder of the `PATH` has the program.
fn in_path(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|folder| {
        folder.join(program).is_file() || folder.join(format!("{program}.exe")).is_file()
    })
}

/// Copies each old variable `SCYLLA_AGENT_*` to its name `SCYLLA_RUNNER_*` when the new name is
/// not set.
pub(super) fn old_variables() {
    for name in [
        "CONFIG",
        "WORKSPACE_ROOT",
        "CAPACITY",
        "CONTAINER_RUNTIME",
        "KEEP_WORKSPACE",
    ] {
        let new = format!("SCYLLA_RUNNER_{name}");
        if std::env::var_os(&new).is_some() {
            continue;
        }
        if let Some(value) = std::env::var_os(format!("SCYLLA_AGENT_{name}")) {
            std::env::set_var(new, value);
        }
    }
}

/// The path `new` in the folder of the runner, or the path `old` in the folder of an old install
/// when only this path exists, and this user owns it and its folder.
pub(super) fn in_home(new: &str, old: &str) -> PathBuf {
    let new = home("scylla-runner").join(new);
    let old = home("scylla-agent").join(old);
    if !new.exists() && owned(&old) && old.parent().is_some_and(owned) {
        old
    } else {
        new
    }
}

/// Tells if `path` exists, and on Unix if this user owns it, with no follow of a link.
fn owned(path: &Path) -> bool {
    #[cfg(unix)]
    let owner = |meta: std::fs::Metadata| {
        std::os::unix::fs::MetadataExt::uid(&meta) == nix::unistd::geteuid().as_raw()
    };
    #[cfg(not(unix))]
    let owner = |_| true;
    std::fs::symlink_metadata(path).is_ok_and(owner)
}

/// The folder with the name `name`: `%LOCALAPPDATA%\<name>` on Windows. On Unix,
/// `/var/lib/<name>` for root, and `~/.<name>` for another user.
fn home(name: &str) -> PathBuf {
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join(name);
    }
    #[cfg(unix)]
    if !nix::unistd::geteuid().is_root() {
        if let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty()) {
            return PathBuf::from(home).join(format!(".{name}"));
        }
    }
    PathBuf::from("/var/lib").join(name)
}
