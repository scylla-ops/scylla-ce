//! The task of the retention: each hour, it deletes the sessions, the one-time tokens and the
//! invitations whose use ended before their time in the settings, and the proof of the terms of the
//! accounts deleted before their time. It also erases the origin of the sign-up of the accounts of
//! more than 14 months.

use std::time::Duration;

use chrono::{DateTime, Months, Utc};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::task::JoinHandle;

use super::{store, RetentionSettings};
use crate::Error;

/// The time between two passes.
const TICK: Duration = Duration::from_secs(60 * 60);

/// The life of the origin of a sign-up, in calendar months after the creation of the account.
const SIGN_UP_SOURCE_MONTHS: u32 = 14;

/// Starts the task: each hour, it runs one pass.
pub(crate) fn spawn(pool: PgPool, settings: RetentionSettings) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + TICK, TICK);
        loop {
            ticks.tick().await;
            if let Err(error) = run(&pool, &settings).await {
                tracing::warn!(%error, "the old sessions, links, invitations, proofs and origins stay");
            }
        }
    })
}

/// Runs one pass: deletes the closed sessions, the used or ended one-time tokens, the accepted or
/// ended invitations and the proof of the terms of the deleted accounts, each after its time in the
/// settings. Then it erases the origin of the sign-up of the old accounts.
pub async fn run(pool: &PgPool, settings: &RetentionSettings) -> Result<(), Error> {
    let now = OffsetDateTime::now_utc();
    let mut tx = pool.begin().await?;
    store::purge_sessions(&mut tx, now - settings.session_history).await?;
    store::purge_one_time_tokens(&mut tx, now - settings.one_time_token_retention).await?;
    store::purge_invitations(&mut tx, now - settings.invitation_retention).await?;
    store::purge_terms_proofs(&mut tx, now - settings.terms_proof_retention).await?;
    store::erase_sign_up_sources(&mut tx, months_before(now, SIGN_UP_SOURCE_MONTHS)).await?;
    tx.commit().await?;
    Ok(())
}

/// Returns the time some calendar months before a time, in UTC. A day that the month does not have
/// gives the last day of the month.
fn months_before(now: OffsetDateTime, months: u32) -> OffsetDateTime {
    let before = DateTime::<Utc>::from_timestamp(now.unix_timestamp(), now.nanosecond())
        .and_then(|now| now.checked_sub_months(Months::new(months)))
        .expect("a time in the range of chrono");
    OffsetDateTime::from_unix_timestamp(before.timestamp())
        .and_then(|time| time.replace_nanosecond(before.timestamp_subsec_nanos()))
        .expect("a time in the range of time")
}

#[cfg(test)]
mod tests {
    //! Unit tests of the calendar months.

    use time::{Duration, OffsetDateTime};

    use super::months_before;

    /// Returns a time from its seconds since 1970 and some nanoseconds.
    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(seconds).unwrap() + Duration::nanoseconds(123_456_789)
    }

    /// 2028-04-30 13:45:10 gives 2027-02-28 13:45:10, the last day of a short month, and 2028-04-15
    /// gives 2027-02-15. The time of the day stays.
    #[test]
    fn months_before_counts_calendar_months() {
        assert_eq!(months_before(at(1_840_715_110), 14), at(1_803_822_310));
        assert_eq!(months_before(at(1_839_369_600), 14), at(1_802_649_600));
    }
}
