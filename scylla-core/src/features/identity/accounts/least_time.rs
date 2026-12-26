//! The least time of an answer that must not tell if an account exists.

use std::future::Future;
use std::time::Duration;

/// The least time between the hash of a password and the answer. It is much longer than the writes
/// of the slowest case, so each case answers at the same time.
const LEAST: Duration = Duration::from_millis(100);

/// Runs the work of a request, and gives its result after `LEAST` at the soonest.
pub(super) async fn at_least<T>(work: impl Future<Output = T>) -> T {
    let (result, ()) = tokio::join!(work, tokio::time::sleep(LEAST));
    result
}
