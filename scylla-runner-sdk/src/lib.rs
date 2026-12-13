//! The runner of Scylla as a library: it joins an App of a workspace with a key pair that it
//! makes, keeps a stream open with the server, and runs the jobs that the server gives it. An
//! author builds a runner with hooks around the jobs and the nodes, and with an executor that
//! runs the nodes.

mod cli;
mod config;
mod extend;
mod identity;
mod jobs;
mod runner;
mod stream;

pub use config::RunnerConfig;
pub use extend::{
    Attempt, BoxFuture, Context, EnvVar, Error, Executor, Exit, Hook, Job, Log, Node, Outcome,
    Session, Shell, Step, Stop,
};
pub use identity::{join, join_and_save, load_or_join};
pub use jobs::LocalExecutor;
pub use runner::{Runner, RunnerBuilder, RunnerError, Settings};
pub use stream::RUNNER_PROTOCOL;
