//! The runner as a whole: its builder and its rules, its settings, its errors, and the loop of
//! its streams.

mod builder;
mod error;
mod rules;
mod settings;
mod supervisor;

pub use builder::{Runner, RunnerBuilder};
pub use error::RunnerError;
pub use settings::Settings;
