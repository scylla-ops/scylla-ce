//! A runner and its builder: the program, its version, the suggested labels, the hooks and the
//! executor.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use super::rules;
use super::RunnerError;
use crate::extend::{Executor, Hook};
use crate::jobs::LocalExecutor;

/// The program of the official runner.
pub(crate) const OFFICIAL: &str = "scylla-runner";

/// Makes the executor from the `LocalExecutor` of the runner.
type MakeExecutor = Box<dyn FnOnce(LocalExecutor) -> Box<dyn Executor>>;

/// A runner: a program with its hooks and its executor. A clone shares the same runner.
#[derive(Clone)]
pub struct Runner(Arc<Inner>);

/// What a runner holds.
struct Inner {
    /// The name of the program.
    program: String,
    /// The version of the program.
    version: String,
    /// The labels that the runner suggests to the admins.
    suggested_labels: Vec<String>,
    /// The hooks with their names, in the order of the registration.
    hooks: Vec<(String, Box<dyn Hook>)>,
    /// The executor of the run nodes.
    executor: Box<dyn Executor>,
    /// The container runtime of the executor.
    container_runtime: Option<String>,
}

/// The builder of a runner.
#[must_use]
pub struct RunnerBuilder {
    /// The name and the version of the program.
    program: Option<(String, String)>,
    /// The labels that the runner suggests to the admins.
    suggested_labels: Vec<String>,
    /// The hooks, in the order of the registration.
    hooks: Vec<Box<dyn Hook>>,
    /// Makes the executor.
    executor: MakeExecutor,
}

impl Runner {
    /// Starts the builder of a runner. With no call, the runner is the official program
    /// `scylla-runner`, with `LocalExecutor` and no hook.
    pub fn builder() -> RunnerBuilder {
        RunnerBuilder {
            program: None,
            suggested_labels: Vec::new(),
            hooks: Vec::new(),
            executor: Box::new(|local| Box::new(local)),
        }
    }

    /// Returns the name of the program.
    pub(crate) fn program(&self) -> &str {
        &self.0.program
    }

    /// Returns the version of the program.
    pub(crate) fn version(&self) -> &str {
        &self.0.version
    }

    /// Returns the labels that the runner suggests to the admins.
    pub(crate) fn suggested_labels(&self) -> &[String] {
        &self.0.suggested_labels
    }

    /// Returns `true` for the official program `scylla-runner`.
    pub(crate) fn is_official(&self) -> bool {
        self.0.program == OFFICIAL
    }

    /// Returns the hooks with their names, in the order of the registration.
    pub(crate) fn hooks(&self) -> impl DoubleEndedIterator<Item = (&str, &dyn Hook)> {
        self.0
            .hooks
            .iter()
            .map(|(name, hook)| (name.as_str(), hook.as_ref()))
    }

    /// Returns the container runtime of the executor.
    pub(crate) fn container_runtime(&self) -> Option<&str> {
        self.0.container_runtime.as_deref()
    }

    /// Returns the executor.
    pub(crate) fn executor(&self) -> &dyn Executor {
        self.0.executor.as_ref()
    }
}

impl RunnerBuilder {
    /// Sets the name and the version of the program. The server shows them. The name is not
    /// empty, has at most 100 characters and no control character, and so is the version.
    pub fn program(mut self, name: impl Into<String>, version: impl Into<String>) -> Self {
        self.program = Some((name.into(), version.into()));
        self
    }

    /// Adds a label that the runner suggests to the admins. A suggestion never places a job: only
    /// an admin gives a label. A label has 1 to 32 characters of `a-z`, `0-9`, `.`, `_` and `-`,
    /// with a letter or a digit first. A runner suggests at most 16 labels, each one time.
    pub fn suggest_label(mut self, label: impl Into<String>) -> Self {
        self.suggested_labels.push(label.into());
        self
    }

    /// Adds a hook. The before-calls run in the order of the registration, and the after-calls
    /// in the reverse order.
    pub fn hook(mut self, hook: impl Hook + 'static) -> Self {
        self.hooks.push(Box::new(hook));
        self
    }

    /// Sets the executor of the run nodes, in place of `LocalExecutor`.
    pub fn executor(mut self, executor: impl Executor + 'static) -> Self {
        self.executor = Box::new(move |_| Box::new(executor));
        self
    }

    /// Sets an executor made from the `LocalExecutor` of the runner, for example a wrapper of it.
    /// Under [`RunnerBuilder::main`], the `LocalExecutor` has the container runtime of
    /// `--container-runtime`. Under [`RunnerBuilder::build`], it has no container runtime.
    pub fn executor_with<E, F>(mut self, make: F) -> Self
    where
        E: Executor + 'static,
        F: FnOnce(LocalExecutor) -> E + 'static,
    {
        self.executor = Box::new(move |local| Box::new(make(local)));
        self
    }

    /// Checks the program, its version and the labels, and builds the runner. With no executor,
    /// the runner uses `LocalExecutor` with no container runtime.
    pub fn build(self) -> Result<Runner, RunnerError> {
        self.finish(LocalExecutor::new(None))
    }

    /// Returns the name of the program as given, before its check.
    pub(crate) fn name(&self) -> &str {
        self.program.as_ref().map_or(OFFICIAL, |(name, _)| name)
    }

    /// Checks the program, its version and the labels. Returns the program, its version and the
    /// labels, trimmed.
    pub(crate) fn check(&self) -> Result<(String, String, Vec<String>), RunnerError> {
        let (program, version) = match &self.program {
            Some((program, version)) => (program.as_str(), version.as_str()),
            None => (OFFICIAL, scylla_proto::version::text()),
        };
        let program = rules::text("program name", program).map_err(RunnerError::Invalid)?;
        let version = rules::text("version", version).map_err(RunnerError::Invalid)?;
        let labels = rules::labels(&self.suggested_labels).map_err(RunnerError::Invalid)?;
        Ok((program, version, labels))
    }

    /// Checks the program, its version and the labels, and builds the runner with this
    /// `LocalExecutor` for the default executor. Reads the name of each hook and the container
    /// runtime one time. A panic there gives an error.
    pub(crate) fn finish(self, local: LocalExecutor) -> Result<Runner, RunnerError> {
        let (program, version, suggested_labels) = self.check()?;
        let (hooks, make) = (self.hooks, self.executor);
        let read = std::panic::catch_unwind(AssertUnwindSafe(move || {
            let executor = make(local);
            let container_runtime = executor.container_runtime().map(str::to_owned);
            let hooks: Vec<_> = hooks
                .into_iter()
                .map(|hook| (hook.name().to_owned(), hook))
                .collect();
            (hooks, executor, container_runtime)
        }));
        let Ok((hooks, executor, container_runtime)) = read else {
            let reason = "a hook name, the executor or its container runtime panicked";
            return Err(RunnerError::Invalid(reason.to_owned()));
        };
        Ok(Runner(Arc::new(Inner {
            program,
            version,
            suggested_labels,
            hooks,
            executor,
            container_runtime,
        })))
    }
}
