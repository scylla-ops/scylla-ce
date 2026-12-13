//! The default executor: each attempt is a child process or a container on this machine, with a
//! clean environment and a stop of its whole process group.

use std::process::Stdio;

use scylla_proto::pipelines::v1::LogStream;
use tokio::process::Command;

use super::command;
use super::output;
use super::process::Process;
use crate::extend::{Attempt, BoxFuture, Context, Error, Executor, Exit, Job, Session, Step};

/// The executor of the official runner: a process on this machine, or a container of the
/// container runtime. Wrap it to add code around each attempt.
#[derive(Clone, Debug, Default)]
pub struct LocalExecutor {
    /// The container runtime, for example `docker`, or `None` for no container.
    runtime: Option<String>,
}

impl LocalExecutor {
    /// Makes the executor with a container runtime, for example `docker` or `podman`, or `None`
    /// to run no container step.
    pub fn new(container_runtime: Option<String>) -> Self {
        Self {
            runtime: container_runtime,
        }
    }
}

impl Executor for LocalExecutor {
    fn container_runtime(&self) -> Option<&str> {
        self.runtime.as_deref()
    }

    fn open<'a>(
        &'a self,
        job: &'a Job,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        let session = LocalSession {
            job: job.clone(),
            runtime: self.runtime.clone(),
        };
        Box::pin(async move { Ok(Box::new(session) as Box<dyn Session>) })
    }

    fn remove_workspace<'a>(&'a self, job: &'a Job) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(remove(job, self.runtime.as_deref()))
    }
}

/// The session of one job on this machine.
struct LocalSession {
    /// The job.
    job: Job,
    /// The container runtime.
    runtime: Option<String>,
}

impl Session for LocalSession {
    fn run<'a>(
        &'a self,
        attempt: &'a Attempt,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Exit, Error>> {
        Box::pin(self.once(attempt, cx))
    }
}

impl LocalSession {
    /// Runs one attempt until its end or its stop signal.
    async fn once(&self, attempt: &Attempt, cx: &Context) -> Result<Exit, Error> {
        // Start the process with its output pipes.
        let mut command = command::build(&self.job, self.runtime.as_deref(), attempt).await?;
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null());
        let program = command
            .as_std()
            .get_program()
            .to_string_lossy()
            .into_owned();
        let node = &attempt.node;
        let script = node.image.is_none() && matches!(node.step, Step::Script { .. });
        let mut child =
            Process::spawn(command).map_err(|error| not_started(&program, script, &error))?;
        let readers = [
            child
                .stdout()
                .map(|out| output::read(out, LogStream::Stdout, cx.log.clone())),
            child
                .stderr()
                .map(|err| output::read(err, LogStream::Stderr, cx.log.clone())),
        ];

        // Wait for the end or the stop signal, then for the last lines.
        let end = tokio::select! {
            status = child.wait() => {
                let code = status.ok().and_then(|status| status.code());
                Ok(code.map_or_else(Exit::unknown, Exit::with_code))
            }
            () = cx.stop.wait() => {
                self.stop(&mut child, attempt).await;
                Err("the attempt stopped".into())
            }
        };
        for reader in readers.into_iter().flatten() {
            let _ = reader.await;
        }
        end
    }

    /// Stops the processes of an attempt, and its container.
    async fn stop(&self, child: &mut Process, attempt: &Attempt) {
        if let (Some(runtime), Some(_)) = (&self.runtime, &attempt.node.image) {
            let _ = Command::new(runtime)
                .args(["kill", &attempt.name])
                .output()
                .await;
        }
        child.stop().await;
    }
}

/// Says which program did not start and why. The error of the system does not name it. On Windows,
/// a script needs a shell that a default install of Git does not put on the path.
fn not_started(program: &str, script: bool, error: &std::io::Error) -> String {
    if error.kind() != std::io::ErrorKind::NotFound {
        return format!("the program {program} did not start: {error}");
    }
    let missing = format!("the runner did not find the program {program} on its PATH");
    if script && cfg!(windows) {
        return format!(
            "{missing}. A script runs with sh or bash. On Windows, install Git for Windows, add \
             its bin folder (for example C:\\Program Files\\Git\\bin) to the PATH, and start the \
             runner again."
        );
    }
    missing
}

/// Deletes the work folder of a job. A container can write files that this user cannot delete, so
/// after a failure a container of the same image empties the folder.
async fn remove(job: &Job, runtime: Option<&str>) -> Result<(), Error> {
    if tokio::fs::remove_dir_all(&job.dir).await.is_ok() {
        return Ok(());
    }
    let image = job
        .image
        .as_deref()
        .filter(|image| command::valid_image(image));
    if let (Some(runtime), Some(image)) = (runtime, image) {
        let mount = format!("{}:/work", job.dir.display());
        let emptied = Command::new(runtime)
            .args(["run", "--rm", "-v", &mount, "--entrypoint", "find", image])
            .args(["/work", "-mindepth", "1", "-delete"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
        if let Err(error) = emptied {
            tracing::warn!(
                %error,
                "the container that empties a work folder did not start"
            );
        }
    }
    Ok(tokio::fs::remove_dir_all(&job.dir).await?)
}

#[cfg(test)]
mod tests {
    //! Unit tests of the reason of a process that did not start.

    use std::io::{Error, ErrorKind};

    use super::not_started;

    /// The reason names a program that the runner did not find.
    #[test]
    fn a_missing_program_is_named() {
        // given
        let error = Error::from(ErrorKind::NotFound);

        // when
        let reason = not_started("deploy-tool", false, &error);

        // then
        assert_eq!(
            reason,
            "the runner did not find the program deploy-tool on its PATH"
        );
    }

    /// A missing shell says how to fix it on Windows.
    #[cfg(windows)]
    #[test]
    fn a_missing_shell_says_how_to_fix_it() {
        // given
        let error = Error::from(ErrorKind::NotFound);

        // when
        let reason = not_started("sh", true, &error);

        // then
        assert!(reason.starts_with("the runner did not find the program sh on its PATH."));
        assert!(reason.contains("install Git for Windows"), "{reason}");
    }

    /// Another error keeps the words of the system.
    #[test]
    fn another_error_keeps_its_words() {
        // given
        let error = Error::from(ErrorKind::PermissionDenied);

        // when
        let reason = not_started("deploy-tool", true, &error);

        // then
        assert!(reason.starts_with("the program deploy-tool did not start: "));
    }
}
