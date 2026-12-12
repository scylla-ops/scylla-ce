//! The stream of the runner: the host that it tells, its protocol, the samples of its machine, the
//! life of a stream, and one session of the stream.

mod host;
mod life;
mod machine;
mod protocol;
mod session;

pub(crate) use host::hostname;
pub(crate) use life::Life;
pub(crate) use machine::Machine;
pub use protocol::RUNNER_PROTOCOL;
pub(crate) use session::{session, End, Shared};
