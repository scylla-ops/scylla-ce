//! The command line of a runner: `join`, `run`, `--protocol`, the Windows service, and the
//! fallbacks to an old install.

mod args;
mod command;
mod paths;
#[cfg(windows)]
mod service;
