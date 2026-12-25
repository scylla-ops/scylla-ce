//! The check of a password: the same answer for each refusal, the count of the failures, and the
//! lockout of an account.

use scylla_domain::identity::actors::ActorId;
use scylla_domain::identity::users::{Identifier, UserStatus};
use scylla_extension::AccessError;
use time::OffsetDateTime;
use tracing::Instrument;

use super::{mails, password, store, AccountContext};
use crate::features::notifications::{self, kinds};
use crate::Error;

/// The user of a right password.
pub(crate) enum Checked {
    /// The account is active.
    Active(ActorId),
    /// The account waits for the check of its email: the caller must refuse it.
    Waiting(ActorId),
}

/// Checks an email or a handle and a password, and returns the user. Each refusal has the same
/// answer: an identifier that is not valid, an unknown one, a wrong password, and a disabled
/// account. A locked account is not checked. `label` names the attempt in the log, and it is never
/// the plain identifier.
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

    // Count a failure, then refuse.
    let credentials = match credentials {
        Some(credentials) if matches => credentials,
        Some(credentials) => {
            let mut tx = ctx.pool.begin().await?;
            let lock = store::record_failure(&mut tx, credentials.user).await?;
            let new_lock = lock.is_some() && record_lock(&mut tx, credentials.user).await?;
            let to = match new_lock {
                true => store::find_user(&mut tx, credentials.user).await?,
                false => None,
            };
            tx.commit().await?;
            failed(label, if locked { "locked" } else { "password" });
            if lock.is_some() {
                tracing::info!(event = "account.locked", user = %credentials.user);
            }
            send_lock_mail(ctx, to.and_then(|user| user.email).zip(lock));
            return Err(invalid());
        }
        None => {
            failed(label, "unknown");
            return Err(invalid());
        }
    };

    // Refuse a disabled account, and tell the caller if the account waits.
    match credentials.status {
        UserStatus::Active => Ok(Checked::Active(credentials.user)),
        UserStatus::Pending => {
            failed(label, "not_verified");
            Ok(Checked::Waiting(credentials.user))
        }
        UserStatus::Disabled => {
            failed(label, "disabled");
            Err(invalid())
        }
    }
}

/// Records the fact of a lockout, at most one for each hour. Returns `true` for a new fact.
async fn record_lock(tx: &mut scylla_extension::Tx<'_>, user: ActorId) -> Result<bool, Error> {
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
