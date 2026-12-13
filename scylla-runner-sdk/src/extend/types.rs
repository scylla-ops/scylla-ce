//! The public types of a job for the hooks and the executors: the job, a run node, its step, its
//! variables, an attempt, its exit, and the outcome of a node or of a job.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

/// A job that the runner runs.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Job {
    /// The id of the job.
    pub id: String,
    /// The id of the pipeline of the job.
    pub pipeline: String,
    /// The id of the project of the pipeline.
    pub project: String,
    /// The local work folder of the job, with its code after the checkout.
    pub dir: PathBuf,
    /// The image of the first container node, for the delete of the work folder.
    pub(crate) image: Option<String>,
}

impl Job {
    /// Returns the base variables of a node of the job: its job, its node, its pipeline and its
    /// project.
    pub(crate) fn base(&self, node: &str) -> [(&'static str, String); 4] {
        [
            ("SCYLLA_JOB_ID", self.id.clone()),
            ("SCYLLA_NODE_ID", node.to_owned()),
            ("SCYLLA_PIPELINE_ID", self.pipeline.clone()),
            ("SCYLLA_PROJECT_ID", self.project.clone()),
        ]
    }
}

/// A run node of a job. A `before_node` hook can change each public field.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Node {
    /// The id of the node.
    pub(crate) id: String,
    /// What the node runs.
    pub step: Step,
    /// The variables of the node, after the base variables.
    pub env: Vec<EnvVar>,
    /// The work folder of the node, relative to the work folder of the job.
    pub working_dir: PathBuf,
    /// The container image of the node, or `None` for a process on the machine.
    pub image: Option<String>,
    /// The longest time of one attempt.
    pub timeout: Duration,
}

impl Node {
    /// Returns the id of the node.
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// What a run node runs.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// A program and its arguments. An empty list is a node with no step.
    Program {
        /// The program, then its arguments.
        argv: Vec<String>,
    },
    /// A script for a shell.
    Script {
        /// The shell of the script.
        shell: Shell,
        /// The text of the script.
        source: String,
    },
}

/// The shell of a script.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    /// `sh -e`.
    Sh,
    /// `bash -o pipefail -e`.
    Bash,
}

/// An environment variable. The value of a masked variable shows as `***` in the logs.
#[non_exhaustive]
#[derive(Clone, PartialEq, Eq)]
pub struct EnvVar {
    /// The name.
    pub name: String,
    /// The value.
    pub value: String,
    /// `true` for a secret.
    pub masked: bool,
}

impl EnvVar {
    /// Makes a variable.
    pub fn new(name: impl Into<String>, value: impl Into<String>, masked: bool) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            masked,
        }
    }
}

impl fmt::Debug for EnvVar {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = if self.masked { "***" } else { &self.value };
        formatter
            .debug_struct("EnvVar")
            .field("name", &self.name)
            .field("value", &value)
            .field("masked", &self.masked)
            .finish()
    }
}

/// One attempt of a run node.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Attempt {
    /// The node after the `before_node` hooks.
    pub node: Node,
    /// The number of the attempt, from 1.
    pub number: u32,
    /// A unique name, `scylla-<job>-<node>-<number>`, for example for a container.
    pub name: String,
    /// The base variables (`CI`, `SCYLLA_JOB_ID`, `SCYLLA_NODE_ID`, `SCYLLA_PIPELINE_ID`,
    /// `SCYLLA_PROJECT_ID`), then the variables of the node. A later variable wins.
    pub env: Vec<EnvVar>,
}

/// The end of an attempt.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
    /// The exit code, or `None` if the process has none.
    code: Option<i32>,
}

impl Exit {
    /// An exit with a code. The code 0 is a success.
    pub fn with_code(code: i32) -> Self {
        Self { code: Some(code) }
    }

    /// An exit with no code, for example a process that a signal stopped. It is a failure.
    pub fn unknown() -> Self {
        Self { code: None }
    }

    /// Returns the exit code.
    pub fn code(&self) -> Option<i32> {
        self.code
    }
}

/// The outcome of a node or of a job.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It completed.
    Completed,
    /// It failed, with the reason.
    Failed(String),
    /// A cancel, a stop of the runner, or the failure of another node stopped it.
    Stopped,
}
