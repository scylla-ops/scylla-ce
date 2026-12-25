//! The person who connects a GitHub account: who they are, whether they administer the account,
//! and the repositories that they can access. The connection keeps what GitHub answered, and
//! never the token of the person.

use scylla_domain::integrations::connections::{AccountKind, GitHubPerson, VcsConnectionId};
use scylla_domain::projects::ProjectId;
use scylla_extension::Tx;

use super::calls::{github, people};
use super::install;
use super::store::{self, grants, people as admins};
use crate::features::integrations::IntegrationContext;
use crate::infra::vcs::Hidden;
use crate::Error;

/// What GitHub tells about the administration of an account by a person.
enum Administration {
    /// The person administers the account.
    Proven,
    /// The person does not administer the account.
    Refused,
    /// GitHub gave no answer.
    Unknown,
}

/// What GitHub tells about the person who connects an account.
pub(super) struct Proof {
    /// The person.
    pub(super) person: GitHubPerson,
    /// The administration of the account by the person.
    administration: Administration,
    /// The ids of the repositories of the installation that the person can access, or `None` for
    /// a suspended installation.
    repositories: Option<Vec<String>>,
    /// The ids of the linked repositories that the person does not give and that no other person
    /// gives (`settle::refused`).
    pub(super) refused: Vec<String>,
}

impl Proof {
    /// Returns the repositories that the person can access, or `None` for an administrator, who
    /// gives each repository, and for a suspended installation.
    pub(super) fn limited(&self) -> Option<&[String]> {
        match self.administration {
            Administration::Proven => None,
            Administration::Refused | Administration::Unknown => self.repositories.as_deref(),
        }
    }
}

/// Reads the person of a user token, their administration of the account of an installation, and
/// the repositories of the installation that they can access.
pub(super) async fn read(
    ctx: &IntegrationContext,
    user: &Hidden,
    installation: u64,
    found: &github::Installation,
) -> Result<Proof, Error> {
    // Read the person, and what they administer.
    let person = people::person(&ctx.clients, user).await;
    let person = person.map_err(install::failed)?;
    let administration = administration(ctx, user, &found.account, &person).await;

    // Read their repositories. A suspended installation gives none.
    let repositories = match found.suspended_at {
        Some(_) => None,
        None => {
            let listed = people::repositories(&ctx.clients, user, installation).await;
            Some(listed.map_err(install::failed)?)
        }
    };
    Ok(Proof {
        person,
        administration,
        repositories,
        refused: Vec::new(),
    })
}

/// Reads the administration of an account by a person: a person administers their own account,
/// and an active `admin` administers an organization.
async fn administration(
    ctx: &IntegrationContext,
    user: &Hidden,
    account: &github::Account,
    person: &GitHubPerson,
) -> Administration {
    let administers = match account.account_kind() {
        AccountKind::Organization => people::administers(&ctx.clients, user, account.id).await,
        AccountKind::User | AccountKind::ServiceAccount => Ok(account.id == person.id),
    };
    match administers {
        Ok(true) => Administration::Proven,
        Ok(false) => Administration::Refused,
        Err(error) => {
            tracing::warn!(%error, "the administration of a GitHub account is unknown");
            Administration::Unknown
        }
    }
}

/// Prepares a connection that a new installation took over, before `record`: a linked repository
/// with no grant needs the access of a person now. The grants of the other people stay.
pub(super) async fn take_over(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    proof: &Proof,
) -> Result<(), Error> {
    grants::refuse(tx, id, &proof.person, None).await
}

/// Keeps the proof of a person on a connection: the administrator of the account, or the grants
/// of the repositories that the person can access, with a lost grant for the refused ones. Then
/// stops and restores the links that the grants change. A suspended installation gives no list: an
/// administrator then starts the links whose grant was lost.
pub(super) async fn record(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    proof: &Proof,
) -> Result<(), Error> {
    // Keep the administrator, with the grants of the linked repositories.
    let person = &proof.person;
    let mut seen = proof.repositories.clone().unwrap_or_default();
    if matches!(proof.administration, Administration::Proven) {
        admins::set_admin(tx, id, person).await?;
        if proof.repositories.is_none() {
            seen = grants::lost(tx, id).await?;
        }
        let links = store::links(tx, id).await?;
        let linked: Vec<String> = links
            .into_iter()
            .map(|(repository, _)| repository)
            .collect();
        grants::give(tx, id, person, &linked).await?;
    } else if let Some(repositories) = &proof.repositories {
        grants::give(tx, id, person, repositories).await?;
        grants::lose_others(tx, id, person.id, repositories).await?;
        grants::refuse(tx, id, person, Some(&proof.refused)).await?;
    }
    if matches!(proof.administration, Administration::Refused) {
        admins::clear_admin(tx, id, person.id).await?;
    }

    // Change the links, and count the repositories of a connection with no administrator.
    let stopped = grants::stop_links(tx, id).await?;
    let restored = grants::restore_links(tx, id, &seen).await?;
    admins::count_limited(tx, id).await?;
    log_links(id, &stopped, &restored);
    Ok(())
}

/// Logs the links that the access of a person stopped or started again.
pub(super) fn log_links(id: VcsConnectionId, stopped: &[ProjectId], restored: &[ProjectId]) {
    for project in stopped {
        tracing::info!(%project, connection = %id, "a linked repository is not visible");
    }
    for project in restored {
        tracing::info!(%project, connection = %id, "a linked repository is visible again");
    }
}
