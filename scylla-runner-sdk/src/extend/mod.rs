//! The public API of the extensions: the types of a job, the hooks, the executor and its session,
//! and the context of each call.

mod context;
mod traits;
mod types;

pub use context::{Context, Log, Stop};
pub use traits::{BoxFuture, Error, Executor, Hook, Session};
pub use types::{Attempt, EnvVar, Exit, Job, Node, Outcome, Shell, Step};
