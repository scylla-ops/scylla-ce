//! The Community edition: the core with no extra plugin.

mod app;
mod cli;

pub use app::edition;
pub use cli::{command, parse};
