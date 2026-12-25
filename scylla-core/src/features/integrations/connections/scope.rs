//! The repositories that a GitHub connection gives: all those of the installation while an
//! administrator of the account connects it, else those that a person can access. The list, the
//! link and the checkout of a repository take their repositories from here.

use std::sync::Arc;

use scylla_domain::integrations::connections::{GitHubPerson, VcsConnection, VcsConnectionId};
use scylla_domain::integrations::VcsProvider;
use scylla_extension::{Rejection, Tx};

use super::access::{self, Access, Repository};
use super::calls::github::{self, GitHubRepository};
use super::person::log_links;
use super::store::installations::REPOSITORY_NOT_VISIBLE;
use super::store::{self, grants, people};
use super::{credentials, install};
use crate::features::integrations::IntegrationContext;
use crate::infra::vcs::{GitHubApp, ProviderError};
use crate::Error;

/// The repositories that a connection gives, and who gives them.
struct Given {
    /// The repositories, in the order of GitHub.
    repositories: Vec<GitHubRepository>,
    /// The administrator who gives the full list, or `None` for a limited list.
    admin: Option<GitHubPerson>,
    /// The App of the connection.
    app: Arc<GitHubApp>,
    /// The id of the installation.
    installation: u64,
}

/// Returns the repositories that a GitHub connection gives, in the order of GitHub.
pub(super) async fn repositories(
    ctx: &IntegrationContext,
    connection: &VcsConnection,
) -> Result<Vec<GitHubRepository>, Error> {
    Ok(given(ctx, connection).await?.repositories)
}

/// Returns a repository that a GitHub connection gives, for a new link, after a check of the
/// access now. Also returns the administrator who gives it, for its grant. Another repository
/// gives `REPOSITORY_NOT_VISIBLE`.
pub(crate) async fn for_link(
    ctx: &IntegrationContext,
    connection: &VcsConnection,
    external_id: &str,
) -> Result<(GitHubRepository, Option<GitHubPerson>), Error> {
    // Find the repository in the list of the connection.
    let given = given(ctx, connection).await?;
    let mut repositories = given.repositories.into_iter();
    let repository = repositories.find(|repository| repository.id.to_string() == external_id);
    let repository = repository.ok_or_else(not_visible)?;

    // Check the person of its grant.
    let Some(admin) = given.admin else {
        verify(ctx, connection.id, external_id, &repository.full_name).await?;
        return Ok((repository, None));
    };

    // Else check the administrator.
    let asked = Repository {
        app: &given.app,
        installation: given.installation,
        id: repository.id,
        full_name: &repository.full_name,
    };
    match access::ask(ctx, &asked, &admin).await? {
        Access::Given { person, .. } => Ok((repository, Some(person))),
        Access::Ended => Err(not_visible()),
        Access::Unknown => Err(unknown()),
    }
}

/// Checks that the person of the grant of a repository still has access to it on GitHub, before
/// a read of this repository. The end of the access stops the links of the repository, removes the
/// person as the administrator of the connection, and gives `REPOSITORY_NOT_VISIBLE`. A failed call refuses this read only. A GitLab connection and a
/// repository with no grant pass.
pub(crate) async fn verify(
    ctx: &IntegrationContext,
    id: VcsConnectionId,
    external_id: &str,
    full_name: &str,
) -> Result<(), Error> {
    // Read the connection and the grant.
    let mut tx = ctx.pool.begin().await?;
    let connection = store::find(&mut tx, id).await?;
    let grant = grants::find(&mut tx, id, external_id).await?;
    tx.commit().await?;
    let connection = connection.ok_or(Error::NotFound("connection"))?.connection;
    let (VcsProvider::GitHub, Some(grant)) = (connection.provider, grant) else {
        return Ok(());
    };

    // Ask GitHub for the access of the person.
    if !grant.lost {
        let app = credentials::app_of(ctx, &connection).await?;
        let asked = Repository {
            app: &app,
            installation: number(&connection.external_id)?,
            id: number(external_id)?,
            full_name,
        };
        match access::ask(ctx, &asked, &grant.person).await? {
            Access::Given { person, .. } => {
                let mut tx = ctx.pool.begin().await?;
                grants::confirm(&mut tx, id, external_id, &person).await?;
                tx.commit().await?;
                return Ok(());
            }
            Access::Unknown => return Err(unknown()),
            Access::Ended => {}
        }
    }

    // End the grant, and stop the links of the repository. The person is no administrator now.
    let mut tx = ctx.pool.begin().await?;
    if !grant.lost && grants::lose(&mut tx, id, external_id, &grant).await? {
        people::clear_admin(&mut tx, id, grant.person.id).await?;
    }
    let stopped = grants::stop_links(&mut tx, id).await?;
    people::count_limited(&mut tx, id).await?;
    tx.commit().await?;
    log_links(id, &stopped, &[]);
    Err(not_visible())
}

/// Keeps the grant of the administrator who gives a linked repository, and starts the links of this
/// repository that stopped with `REPOSITORY_NOT_VISIBLE`.
pub(crate) async fn give(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    person: &GitHubPerson,
    external_id: &str,
) -> Result<(), Error> {
    let repository = [external_id.to_owned()];
    grants::give(tx, id, person, &repository).await?;
    let restored = grants::restore_links(tx, id, &repository).await?;
    log_links(id, &[], &restored);
    Ok(())
}

/// The refusal of a repository that a connection does not give.
pub(crate) fn not_visible() -> Error {
    let message = "the connection cannot see this repository";
    Error::Rejected(Rejection::new(REPOSITORY_NOT_VISIBLE, message))
}

/// Reads the repositories of the installation of a connection, and keeps those that the
/// connection gives.
async fn given(ctx: &IntegrationContext, connection: &VcsConnection) -> Result<Given, Error> {
    // Read the repositories of the installation.
    let app = credentials::app_of(ctx, connection).await?;
    let installation = number(&connection.external_id)?;
    let found = github::repositories(&ctx.clients, &app, installation).await;
    let mut given = Given {
        repositories: found.map_err(install::failed)?,
        admin: None,
        app,
        installation,
    };

    // Give each repository while the administrator of the connection is still one.
    let mut tx = ctx.pool.begin().await?;
    let admin = people::admin(&mut tx, connection.id).await?;
    tx.commit().await?;
    if let Some(admin) = admin {
        given.admin = still_admin(ctx, connection.id, &given, admin).await?;
        if given.admin.is_some() {
            return Ok(given);
        }
    }

    // Else keep the repositories that a person gives.
    let mut tx = ctx.pool.begin().await?;
    let ids = grants::given(&mut tx, connection.id).await?;
    tx.commit().await?;
    given
        .repositories
        .retain(|repository| ids.contains(&repository.id.to_string()));
    Ok(given)
}

/// Checks that the administrator of a connection still administers its first private repository,
/// and returns them with their login now. Else the connection loses its administrator. A list with
/// no private repository keeps the administrator with no call.
async fn still_admin(
    ctx: &IntegrationContext,
    id: VcsConnectionId,
    given: &Given,
    admin: GitHubPerson,
) -> Result<Option<GitHubPerson>, Error> {
    // Ask GitHub for the access to the first private repository.
    let Some(repository) = given.repositories.iter().find(|found| found.private) else {
        return Ok(Some(admin));
    };
    let asked = Repository {
        app: &given.app,
        installation: given.installation,
        id: repository.id,
        full_name: &repository.full_name,
    };
    let answer = access::ask(ctx, &asked, &admin).await?;

    // Keep a new login, or remove the administrator.
    let mut tx = ctx.pool.begin().await?;
    let kept = match answer {
        Access::Given {
            person,
            admin: true,
        } => {
            if person.login != admin.login {
                people::rename_admin(&mut tx, id, &person).await?;
            }
            Some(person)
        }
        _ => {
            people::clear_admin(&mut tx, id, admin.id).await?;
            people::count_limited(&mut tx, id).await?;
            None
        }
    };
    tx.commit().await?;
    Ok(kept)
}

/// The refusal of a read when GitHub does not tell the access of the person.
fn unknown() -> Error {
    install::failed(ProviderError::NotFound)
}

/// Reads a GitHub id of a row.
fn number(text: &str) -> Result<u64, Error> {
    text.parse()
        .map_err(|_| Error::Internal(format!("the GitHub id {text:?} is not a number")))
}
