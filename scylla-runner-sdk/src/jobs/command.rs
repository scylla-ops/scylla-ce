//! The command of an attempt: a process or a container, with a clean environment and an empty
//! output file.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::extend::{Attempt, Job, Shell, Step};

/// The variables of the runner that a Windows program needs to start.
#[cfg(windows)]
const SYSTEM: [&str; 6] = ["SystemRoot", "windir", "ComSpec", "PATHEXT", "TEMP", "TMP"];

/// The variable of the output file of a node.
const OUTPUT: &str = "SCYLLA_OUTPUT";

/// The variables that tell the program of a container runtime where its daemon is. The program
/// gets their values, and the container gets only the names of the variables of the attempt.
const RUNTIME: [&str; 4] = [
    "DOCKER_HOST",
    "DOCKER_CONFIG",
    "CONTAINER_HOST",
    "XDG_RUNTIME_DIR",
];

/// The names that a container node cannot set: the program of the container runtime gets the
/// variables of the attempt, so these names change how the runtime runs on the host. The check
/// has no regard to case.
const HOST_NAMES: [&str; 28] = [
    "PATH",
    "HOME",
    "TMPDIR",
    "GCONV_PATH",
    "GODEBUG",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REGISTRY_AUTH_FILE",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "NOTIFY_SOCKET",
    "REGISTRIES_CONFIG_PATH",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "ALLUSERSPROFILE",
];

/// The prefixes of the names that a container node cannot set, for the same reason as
/// [`HOST_NAMES`].
const HOST_PREFIXES: [&str; 14] = [
    "LD_",
    "DYLD_",
    "DOCKER_",
    "CONTAINER_",
    "CONTAINERS_",
    "PODMAN_",
    "BUILDAH_",
    "XDG_",
    "STORAGE_",
    "LISTEN_",
    "_CONTAINERS_",
    "DBUS_",
    "OTEL_",
    "=",
];

/// Makes the command of an attempt: a process in the work folder, or a container with the work
/// folder in `/work`. The environment has only the base variables and the variables of the node.
pub(super) async fn build(
    job: &Job,
    runtime: Option<&str>,
    attempt: &Attempt,
) -> Result<Command, String> {
    // Find the work folder, empty the output file, and write a script to a file.
    let node = &attempt.node;
    let work = job.dir.join(&node.working_dir);
    inside_job(&job.dir, &work).await?;
    tokio::fs::create_dir_all(&work)
        .await
        .map_err(|error| format!("the work folder: {error}"))?;
    inside_job(&job.dir, &work).await?;
    let out = output_file(&job.dir, node.id());
    let failed = |error: std::io::Error| format!("the output file: {error}");
    real_folder(&job.dir.join(".scylla")).await?;
    match tokio::fs::create_dir(out.parent().unwrap_or(&job.dir)).await {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(failed(error)),
        _ => real_folder(out.parent().unwrap_or(&job.dir)).await?,
    }
    new_file(&out, b"").await.map_err(failed)?;
    let (argv, script) = match &node.step {
        Step::Script { shell, source } => {
            let file = format!(".scylla/{}.sh", node.id());
            new_file(&job.dir.join(&file), source.as_bytes())
                .await
                .map_err(|error| format!("the script: {error}"))?;
            let shell = match shell {
                Shell::Bash => vec!["bash", "-o", "pipefail", "-e"],
                _ => vec!["sh", "-e"],
            };
            (shell.into_iter().map(str::to_owned).collect(), Some(file))
        }
        Step::Program { argv } if !argv.is_empty() => (argv.clone(), None),
        _ => return Err("the node has no step".to_owned()),
    };

    // Build a process, or a container of the image.
    let mut command = match (&node.image, runtime) {
        (None, _) => {
            let mut command = Command::new(&argv[0]);
            command.args(&argv[1..]).current_dir(&work);
            if let Some(file) = &script {
                command.arg(job.dir.join(file));
            }
            command
        }
        (Some(image), _) if !valid_image(image) => return Err("the image is not valid".to_owned()),
        (Some(image), Some(runtime)) => {
            host_names(attempt)?;
            let mut command = Command::new(runtime);
            let mount = format!("{}:/work", job.dir.display());
            let parts: Vec<_> = node
                .working_dir
                .iter()
                .map(|part| part.to_string_lossy())
                .collect();
            let workdir = format!("/work/{}", parts.join("/"));
            command.args([
                "run",
                "--rm",
                "--name",
                &attempt.name,
                "-v",
                &mount,
                "-w",
                &workdir,
            ]);
            for var in attempt
                .env
                .iter()
                .map(|var| var.name.as_str())
                .chain([OUTPUT])
            {
                command.args(["-e", var]);
            }
            command.arg(image).args(&argv);
            if let Some(file) = &script {
                command.arg(format!("/work/{file}"));
            }
            command
        }
        (Some(_), None) => return Err("the runner has no container runtime".to_owned()),
    };
    environment(&mut command, job, attempt);
    Ok(command)
}

/// Fails when the deepest part of `work` that exists is outside the folder of the job, after
/// the links.
async fn inside_job(dir: &Path, work: &Path) -> Result<(), String> {
    let mut existing = work;
    while tokio::fs::symlink_metadata(existing).await.is_err() {
        match existing.parent() {
            Some(parent) => existing = parent,
            None => break,
        }
    }
    let real = tokio::try_join!(
        tokio::fs::canonicalize(existing),
        tokio::fs::canonicalize(dir)
    );
    match real {
        Ok((real, dir)) if real.starts_with(&dir) => Ok(()),
        Ok(_) => Err("the work folder is outside the folder of the job".to_owned()),
        Err(error) => Err(format!("the work folder: {error}")),
    }
}

/// Fails when a folder of the runner in the job is a link, or is not a folder.
async fn real_folder(path: &Path) -> Result<(), String> {
    match tokio::fs::symlink_metadata(path).await {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        _ => Err(format!("{} is not a folder", path.display())),
    }
}

/// Writes a new file. It first removes a file or a link at the path, so that the write never
/// follows a link.
async fn new_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    match tokio::fs::remove_file(path).await {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = options.open(path).await?;
    file.write_all(bytes).await?;
    file.flush().await
}

/// Fails when a variable of the attempt has a name that the container runtime reads on the host.
fn host_names(attempt: &Attempt) -> Result<(), String> {
    for var in &attempt.env {
        let name = var.name.to_ascii_uppercase();
        if HOST_NAMES.contains(&name.as_str())
            || HOST_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        {
            return Err(format!(
                "the variable {} cannot go to a container: the container runtime reads it",
                var.name
            ));
        }
    }
    Ok(())
}

/// Returns `false` for an image that the container runtime reads as an option.
pub(super) fn valid_image(image: &str) -> bool {
    !image.starts_with('-')
}

/// Returns the output file of a node in the folder of a job: `.scylla/out/<node>`.
pub(super) fn output_file(dir: &Path, node: &str) -> PathBuf {
    dir.join(".scylla").join("out").join(node)
}

/// Sets a clean environment: the path, a home in the work folder, the output file, then the
/// variables of the attempt. On Windows, it keeps the system variables and puts the user profile
/// in the work folder too. A container step also keeps the settings of its runtime.
fn environment(command: &mut Command, job: &Job, attempt: &Attempt) {
    command.env_clear();
    #[cfg(windows)]
    {
        for name in SYSTEM {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        command.env("USERPROFILE", &job.dir);
    }
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".to_owned());
    command
        .env("PATH", path)
        .env("HOME", &job.dir)
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
        .env("TERM", "dumb");
    let node = attempt.node.id();
    if attempt.node.image.is_some() {
        command.env(OUTPUT, format!("/work/.scylla/out/{node}"));
        runtime_settings(command);
    } else {
        let file = output_file(&job.dir, node);
        command.env(OUTPUT, std::path::absolute(&file).unwrap_or(file));
    }
    for var in &attempt.env {
        command.env(&var.name, &var.value);
    }
}

/// Keeps the settings of the container runtime of the runner. The home of the command is the work
/// folder, so `DOCKER_CONFIG` shows the folder of the settings in the home of the runner.
fn runtime_settings(command: &mut Command) {
    for name in RUNTIME {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    if std::env::var_os("DOCKER_CONFIG").is_none() {
        let settings = std::env::var_os("HOME").map(|home| Path::new(&home).join(".docker"));
        if let Some(settings) = settings.filter(|folder| folder.is_dir()) {
            command.env("DOCKER_CONFIG", settings);
        }
    }
}

#[cfg(test)]
mod tests;
