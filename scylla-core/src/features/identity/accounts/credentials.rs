//! The check of a password: the same answer for each refusal, the count of the failures, and the
//! lockout of an account.

use scylla_domain::identity::actors::ActorId;
use scylla_domain::identity::users::{Identifier, UserStatus};
use scylla_extension::{AccessError, Tx};
use time::OffsetDateTime;
use tracing::Instrument;

use super::least_time::LeastTime;
use super::store::{self, Credentials};
use super::{mails, password, AccountContext};
use crate::features::notifications::{self, kinds};
use crate::Error;

/// The user of a right password.
pub(crate) enum Checked {
    /// The account is active. The session opens in the transaction, which keeps the row of the
    /// password: a failure or a new password at the same time comes after the session.
    Active(ActorId, Tx<'static>),
    /// The account waits for the check of its email: the caller must refuse it. An answer that must
    /// not tell that the account exists comes after the end of the least time.
    Waiting(ActorId, LeastTime),
}

/// What the check of a password finds for a known account.
enum Attempt {
    /// The password is right, and the transaction keeps its row.
    Right(Tx<'static>),
    /// The password is wrong, or it changed during the check.
    Wrong,
    /// The account has a lock.
    Locked,
}

/// Checks an email or a handle and a password, and returns the user. Each refusal has the same
/// answer: an identifier that is not valid, an unknown one, a wrong password, and a disabled
/// account. A locked account is not checked. Each refusal also takes the same time. `label` names the
/// attempt in the log, and it is never the plain identifier.
pub(crate) async fn verify_password(
    ctx: &AccountContext,
    identifier: String,
    label: &str,
    password: String,
) -> Result<Checked, Error> {
    // Read the credentials, and check the password even for an unknown identifier.
    let credentials = match Identifier::parse(identifier) {
        Ok(identifier) => {
            let mut tx = ctx.pool.begin().await?;
            let credentials = store::credentials(&mut tx, &identifier).await?;
            tx.commit().await?;
            credentials
        }
        Err(_) => None,
    };
    let locked = credentials
        .as_ref()
        .and_then(|credentials| credentials.locked_until)
        .is_some_and(|until| until > OffsetDateTime::now_utc());
    let hash = credentials
        .as_ref()
        .and_then(|credentials| credentials.hash.clone());
    let matches = password::verify(password, hash.filter(|_| !locked)).await;
    let least = LeastTime::start();

    // Read a right password again, after the failures and the changes that came during its check.
    let attempt = match &credentials {
        Some(_) if locked => Attempt::Locked,
        Some(found) if matches => read_again(ctx, found).await?,
        _ => Attempt::Wrong,
    };

    // Give the right password of an active or a waiting account its answer at once.
    let (reason, wrong) = match (&credentials, attempt) {
        (None, _) => ("unknown", None),
        (Some(_), Attempt::Locked) => ("locked", None),
        (Some(found), Attempt::Wrong) => ("password", Some(found.user)),
        (Some(found), Attempt::Right(tx)) => match found.status {
            UserStatus::Active => return Ok(Checked::Active(found.user, tx)),
            UserStatus::Pending => {
                tx.rollback().await?;
                failed(label, "not_verified");
                return Ok(Checked::Waiting(found.user, least));
            }
            UserStatus::Disabled => {
                tx.rollback().await?;
                ("disabled", None)
            }
        },
    };
    failed(label, reason);

    // Count a wrong password, and refuse after the least time.
    let count = count_failure(ctx.clone(), wrong);
    let counted = tokio::spawn(count.in_current_span()).await;
    least.end().await;
    counted
        .map_err(|error| Error::Internal(format!("the count of a failure stopped: {error}")))??;
    Err(invalid())
}

/// Reads the password of an account again, after the hash of a right one. The attempts of one
/// account that come at the same time pass here and in `count_failure` one after the other.
async fn read_again(ctx: &AccountContext, found: &Credentials) -> Result<Attempt, Error> {
    let mut tx = ctx.pool.begin().await?;
    let hash = found.hash.as_deref().unwrap_or_default();
    let locked = store::lock_password(&mut tx, found.user, hash).await?;
    if locked == Some(false) {
        return Ok(Attempt::Right(tx));
    }
    tx.rollback().await?;
    Ok(locked.map_or(Attempt::Wrong, |_| Attempt::Locked))
}

/// Counts a failed password of a user, if there is one, and records its lockout. It runs in a task,
/// so it does not stop when the client closes the request.
async fn count_failure(ctx: AccountContext, user: Option<ActorId>) -> Result<(), Error> {
    let Some(user) = user else {
        return Ok(());
    };
    let mut tx = ctx.pool.begin().await?;
    let lock = store::record_failure(&mut tx, user).await?;
    let new_lock = lock.is_some() && record_lock(&mut tx, user).await?;
    let to = match new_lock {
        true => store::find_user(&mut tx, user).await?,
        false => None,
    };
    tx.commit().await?;
    if lock.is_some() {
        tracing::info!(event = "account.locked", %user);
    }
    send_lock_mail(&ctx, to.and_then(|user| user.email).zip(lock));
    Ok(())
}

/// Records the fact of a lockout, at most one for each hour. Returns `true` for a new fact.
async fn record_lock(tx: &mut Tx<'_>, user: ActorId) -> Result<bool, Error> {
    let hour = OffsetDateTime::now_utc().unix_timestamp() / 3600;
    let fact = kinds::about(kinds::ACCOUNT_LOCKED, user).dedupe(format!("locked:{user}:{hour}"));
    notifications::emit(tx, fact).await
}

/// Sends the mail of a lockout to an email in a task: the time of the answer does not tell that
/// the account exists.
fn send_lock_mail(ctx: &AccountContext, to: Option<(String, store::Lock)>) {
    let Some((to, lock)) = to else {
        return;
    };
    let ctx = ctx.clone();
    let task = async move {
        let mail = mails::account_locked(&ctx, &to, lock.until, lock.failures);
        mails::send(&ctx, "account-locked", mail).await;
    };
    tokio::spawn(task.in_current_span());
}

/// Logs the event `account.signin_failed`, with the label of the attempt and the reason.
fn failed(identifier: &str, reason: &'static str) {
    tracing::info!(event = "account.signin_failed", identifier, reason);
}

/// The answer of each refused password check.
pub(super) fn invalid() -> Error {
    AccessError::Unauthenticated("invalid identifier or password".to_owned()).into()
}
