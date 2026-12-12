//! The life of a stream. A proxy between the runner and the server can cut each stream at a fixed
//! age, and a cut loses the messages on their way. The runner learns this age from two cuts at the
//! same age, and then closes its streams itself before it: a stream that the runner closes loses
//! nothing.

use std::time::Duration;

/// The shortest age of a cut that the runner learns from: a younger stream ended for another
/// cause.
const SHORTEST: Duration = Duration::from_secs(60);

/// The largest difference between the ages of two cuts of the same limit.
const SAME: Duration = Duration::from_secs(5);

/// What the runner knows of the life of its streams.
#[derive(Debug, Default)]
pub(crate) struct Life {
    /// The age of the last stream that ended with an error.
    last_cut: Option<Duration>,
    /// The age at which the runner closes a stream, or `None` while it knows no limit.
    limit: Option<Duration>,
}

impl Life {
    /// Starts with the limit of the settings, or with no limit.
    pub(crate) fn new(limit: Option<Duration>) -> Self {
        Self {
            last_cut: None,
            limit,
        }
    }

    /// Returns the age at which the runner closes a stream.
    pub(crate) fn limit(&self) -> Option<Duration> {
        self.limit
    }

    /// Records a stream that ended with an error at an age. After two cuts at the same age, the
    /// limit is nine tenths of this age. A limit never grows.
    pub(crate) fn cut(&mut self, age: Duration) {
        if age < SHORTEST {
            return;
        }
        let previous = self.last_cut.replace(age);
        let Some(previous) = previous.filter(|previous| previous.abs_diff(age) <= SAME) else {
            return;
        };
        let limit = previous.min(age) * 9 / 10;
        if self.limit.is_none_or(|current| limit < current) {
            let seconds = limit.as_secs();
            tracing::info!(
                target: "scylla_runner::stream::life",
                seconds,
                "the streams end at a fixed age: the runner now closes them before it"
            );
            self.limit = Some(limit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes a number of seconds.
    fn seconds(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    /// Two cuts at the same age give a limit before this age.
    #[test]
    fn two_cuts_at_the_same_age_give_a_limit() {
        // given
        let mut life = Life::new(None);

        // when
        life.cut(seconds(1800));
        let after_one = life.limit();
        life.cut(seconds(1799));

        // then
        assert_eq!(after_one, None);
        assert_eq!(life.limit(), Some(seconds(1799) * 9 / 10));
    }

    /// A failed connection between two cuts does not hide them, and it is not a cut.
    #[test]
    fn a_short_stream_is_not_a_cut() {
        // given
        let mut life = Life::new(None);

        // when
        life.cut(seconds(2));
        life.cut(seconds(2));
        let after_short = life.limit();
        life.cut(seconds(600));
        life.cut(seconds(0));
        life.cut(seconds(602));

        // then
        assert_eq!(after_short, None);
        assert_eq!(life.limit(), Some(seconds(540)));
    }

    /// Cuts at different ages are failures of the network: they give no limit.
    #[test]
    fn cuts_at_different_ages_give_no_limit() {
        // given
        let mut life = Life::new(None);

        // when
        life.cut(seconds(300));
        life.cut(seconds(4000));
        life.cut(seconds(900));

        // then
        assert_eq!(life.limit(), None);
    }

    /// A limit never grows, and a shorter one replaces it.
    #[test]
    fn a_limit_never_grows() {
        // given
        let mut life = Life::new(Some(seconds(100)));

        // when
        life.cut(seconds(1800));
        life.cut(seconds(1800));
        let after_long = life.limit();
        life.cut(seconds(90));
        life.cut(seconds(90));

        // then
        assert_eq!(after_long, Some(seconds(100)));
        assert_eq!(life.limit(), Some(seconds(81)));
    }
}
