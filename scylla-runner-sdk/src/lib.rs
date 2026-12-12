//! The runner of Scylla: it joins an App of a workspace with a key pair that it makes, keeps a
//! stream open with the server, and runs the jobs that the server gives it.

mod config;
mod identity;
mod jobs;
mod runner;
mod stream;

pub use config::RunnerConfig;
pub use identity::{join, join_and_save, load_or_join};
pub use runner::{run, RunnerError, Settings};
pub use stream::RUNNER_PROTOCOL;
