#![doc = include_str!("../README.md")]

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
