//! The jobs of the runner: the set of the running jobs, the checkout of their code, the life of a
//! job and of its nodes, the order of the nodes, the default executor, the switches, and their
//! output.

mod call;
mod checkout;
mod command;
mod context;
mod dag;
mod events;
mod job;
mod local;
mod node;
pub(crate) mod output;
mod process;
mod set;
mod switch;

pub(crate) use checkout::{features, Git};
pub(crate) use events::Outbox;
pub use local::LocalExecutor;
pub(crate) use set::JobSet;
