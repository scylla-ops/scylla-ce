//! The check of the access of the person who gives a repository, before an event of this repository.
//! A provider sends an event one time, so the check tries again when GitHub does not answer.

use scylla_domain::integrations::connections::ConnectionState;
use scylla_domain::integrations::links::RepositoryLink;
use time::OffsetDateTime;
use tokio::time::{sleep_until, timeout_at, Duration, Instant};

use crate::features::integrations::connections::credentials;
use crate::features::integrations::connections::scope::{self, Age};
use crate::features::integrations::connections::store::installations::REPOSITORY_NOT_VISIBLE;
use crate::features::integrations::links::store::{self as links, Linked};
use crate::features::integrations::IntegrationContext;
use crate::Error;

/// The longest time of the new tries of one check. The next events of the repository wait during
/// this time. A stop of the server does not wait for the tries: it loses the event.
const LONGEST: Duration = Duration::from_secs(9);

/// Checks that a person still gives the repository of a link. After a failed check, tries again
/// after each wait of `VcsOptions::event_waits`. The end of the access has no new try.
pub(super) async fn access(ctx: &IntegrationContext, link: &RepositoryLink) -> Result<(), Error> {
    // Check one time.
    let (id, name) = (&link.external_id, &link.full_name);
    let verify = || scope::verify(ctx, link.connection_id, id, name, Age::Recent);
    let mut last = verify().await;

    // Check again after each wait, in the longest time.
    let end = Instant::now() + LONGEST;
    for wait in &ctx.settings.event_waits {
        let next = last.as_ref().err().and_then(|error| next(error, *wait));
        let Some(next) = next.filter(|next| *next < end) else {
            break;
        };
        sleep_until(next).await;
        match timeout_at(end, verify()).await {
            Ok(done) => last = done,
            Err(_) => break,
        }
    }
    last
}

/// Reads a link again after the wait of its event. Returns `None` when it is no longer active on the
/// same connection and the same repository.
pub(super) async fn still_linked(
    ctx: &IntegrationContext,
    before: &RepositoryLink,
) -> Result<Option<Linked>, Error> {
    let mut tx = ctx.pool.begin().await?;
    let now = links::find(&mut tx, before.project_id).await?;
    tx.commit().await?;
    Ok(now.filter(|Linked { link, .. }| {
        link.state == ConnectionState::Active
            && link.connection_id == before.connection_id
            && link.external_id == before.external_id
    }))
}

/// Returns the time of the next try after a failed check: after `wait`, and never before the end of
/// a limit of GitHub. Returns `None` when a new try cannot change the answer.
fn next(error: &Error, wait: Duration) -> Option<Instant> {
    match error {
        Error::Rejected(refusal) if refusal.code != REPOSITORY_NOT_VISIBLE => {}
        _ => return None,
    }
    let left = credentials::limit_of(error).map(|until| until - OffsetDateTime::now_utc());
    let left = left.and_then(|left| Duration::try_from(left).ok());
    Instant::now().checked_add(left.unwrap_or_default().max(wait))
}
