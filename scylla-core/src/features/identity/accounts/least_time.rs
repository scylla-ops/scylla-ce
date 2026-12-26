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

#[cfg(test)]
mod tests {
    use tokio::time::{pause, sleep, Instant};

    use super::*;

    /// Returns the time of the answer for a work of this time, on a clock that does not wait.
    async fn answer_time(work: Duration) -> Duration {
        let start = Instant::now();
        at_least(sleep(work)).await;
        start.elapsed()
    }

    /// A short work gets its answer after the least time, and a longer one at its end.
    #[tokio::test]
    async fn at_least_waits_for_the_least_time() {
        // given
        pause();
        let longer = LEAST * 3;

        // when
        let times = [
            answer_time(Duration::ZERO).await,
            answer_time(LEAST / 2).await,
            answer_time(longer).await,
        ];

        // then
        assert_eq!(times, [LEAST, LEAST, longer]);
    }
}
