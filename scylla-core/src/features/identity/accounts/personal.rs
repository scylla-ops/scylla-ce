//! The personal workspace of a user: it comes with the first proof of the email of the user, one
//! time only.

use scylla_domain::identity::actors::ActorId;
use scylla_domain::identity::users::{User, UserStatus};
use scylla_domain::tenancy::slugs::Slug;
use scylla_domain::tenancy::workspaces::{NewSlug, NewWorkspace};
use scylla_domain::Name;
use scylla_extension::Tx;

use super::store;
use crate::features::tenancy::workspaces;
use crate::Error;

/// The name of the workspace that a new user gets.
pub const PERSONAL: &str = "Personal";

/// Makes the personal workspace of a user, with a slug from `source`: its handle or its name. It
/// does not count for the limit of the workspaces.
pub(crate) async fn insert(tx: &mut Tx<'_>, user: ActorId, source: &str) -> Result<(), Error> {
    let personal = NewWorkspace {
        creator: user,
        name: Name::parse(PERSONAL.to_owned()).expect("a valid name"),
        slug: NewSlug::Derived(Slug::derive(source)),
    };
    workspaces::insert(tx, &personal).await?;
    Ok(())
}

/// Makes the personal workspace of a user that waits for its first proof, unless the user owns a
/// workspace alone. Call it before the write that verifies the email or activates the user. Another
/// user gets no lock: a reset holds its token here, and a new reset link locks the user before the
/// tokens.
pub(crate) async fn give_at_first_proof(tx: &mut Tx<'_>, user: ActorId) -> Result<(), Error> {
    // Skip a user that had its first proof, and take no lock on it.
    if find_unproved(tx, user).await?.is_none() || !store::lock_user(tx, user).await? {
        return Ok(());
    }

    // Read again under the lock, so two proofs at the same time make one workspace.
    let Some(found) = find_unproved(tx, user).await? else {
        return Ok(());
    };
    if !workspaces::lock_sole_owned(tx, user).await?.is_empty() {
        return Ok(());
    }

    // Make the workspace with the handle of the user, else with its name.
    let source = found.handle.unwrap_or(found.display_name);
    insert(tx, user, &source).await
}

/// Returns a user that waits for its first proof: it is not active, and it has no verified email.
async fn find_unproved(tx: &mut Tx<'_>, user: ActorId) -> Result<Option<User>, Error> {
    if !store::verified_emails(tx, user).await?.is_empty() {
        return Ok(None);
    }
    let found = store::find_user(tx, user).await?;
    Ok(found.filter(|found| found.status != UserStatus::Active))
}
