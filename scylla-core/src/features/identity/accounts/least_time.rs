//! The least time of an answer that must not tell if an account exists.

use std::time::Duration;

use tokio::time::{sleep_until, Instant};

/// The least time between the hash of a password and the answer. It is much longer than the writes
/// of the slowest case, so each case answers at the same time.
const LEAST: Duration = Duration::from_millis(100);

/// The least time of one answer. It starts at the end of the hash, before any work that depends on
/// the account.
pub(crate) struct LeastTime {
    /// The soonest time of the answer.
    end: Instant,
}

impl LeastTime {
    /// Starts the least time.
    pub(super) fn start() -> Self {
        Self {
            end: Instant::now() + LEAST,
        }
    }

    /// Waits for the end of the least time. A longer work does not wait.
    pub(super) async fn end(self) {
        sleep_until(self.end).await;
    }
}

#[cfg(test)]
mod tests {
    use tokio::time::sleep;

    use super::*;

    /// Returns the time of the answer for a work of this time, on a clock that does not wait.
    async fn answer_time(work: Duration) -> Duration {
        let start = Instant::now();
        let least = LeastTime::start();
        sleep(work).await;
        least.end().await;
        start.elapsed()
    }

    /// A short work gets its answer after the least time, and a longer one at its end.
    #[tokio::test(start_paused = true)]
    async fn end_waits_for_the_least_time() {
        // given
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
