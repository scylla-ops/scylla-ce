//! The access of a person to a repository on GitHub now, asked with a token of the installation
//! that can only read the metadata of this repository.

use scylla_domain::integrations::connections::{GitHubPerson, VcsConnection};
use scylla_domain::integrations::VcsProvider;

use super::calls::people;
use super::credentials;
use crate::features::integrations::IntegrationContext;
use crate::infra::vcs::{GitHubApp, Hidden, ProviderError, TokenScope};
use crate::Error;

/// The most times that a check reads the permission: a second time after a new login.
const TRIES: usize = 2;

/// A repository of an installation of the App.
pub(super) struct Repository<'a> {
    /// The App.
    pub(super) app: &'a GitHubApp,
    /// The id of the installation.
    pub(super) installation: u64,
    /// The id of the repository.
    pub(super) id: u64,
    /// The full name, for example `acme/api`.
    pub(super) full_name: &'a str,
}

impl<'a> Repository<'a> {
    /// Makes a repository of the installation of a connection, from the ids of the rows.
    pub(super) fn of(
        app: &'a GitHubApp,
        connection: &VcsConnection,
        external_id: &str,
        full_name: &'a str,
    ) -> Result<Self, Error> {
        Ok(Self {
            app,
            installation: number(&connection.external_id)?,
            id: number(external_id)?,
            full_name,
        })
    }
}

/// The access of a person to a repository.
pub(super) enum Access {
    /// The person has access.
    Given {
        /// The person, with their login now.
        person: GitHubPerson,
        /// `true` when the person administers the repository.
        admin: bool,
    },
    /// The person has no access, or their account is deleted.
    Ended,
    /// GitHub does not tell.
    Unknown,
}

/// Asks GitHub for the access of a person to a repository. A failed call is an error: it gives no
/// access, and it does not end the access.
pub(super) async fn ask(
    ctx: &IntegrationContext,
    repository: &Repository<'_>,
    person: &GitHubPerson,
) -> Result<Access, Error> {
    let answer = match token(repository).await {
        Ok(token) => read(ctx, &token, repository.full_name, person).await,
        Err(error) => Err(error),
    };
    answer.map_err(|error| failed(repository, error))
}

/// Asks GitHub for the access of the account with an id to a repository, as `ask` does. A deleted
/// account has no access.
pub(super) async fn ask_account(
    ctx: &IntegrationContext,
    repository: &Repository<'_>,
    id: i64,
) -> Result<Access, Error> {
    // Read the login of the account now.
    let token = token(repository).await;
    let token = token.map_err(|error| failed(repository, error))?;

    // Ask for its access.
    match people::person_of(&ctx.clients, &token, id).await {
        Ok(person) => ask(ctx, repository, &person).await,
        Err(ProviderError::NotFound) => Ok(Access::Ended),
        Err(error) => Err(failed(repository, error)),
    }
}

/// Returns a token of the installation that can only read the metadata of a repository.
async fn token(repository: &Repository<'_>) -> Result<Hidden, ProviderError> {
    let scope = TokenScope::default()
        .repository(repository.id)
        .permission("metadata", "read");
    let app = repository.app;
    let token = app.installation_token(repository.installation, &scope);
    Ok(token.await?.token)
}

/// Returns the refusal of a failed call, and makes the App forget a refused token.
fn failed(repository: &Repository<'_>, error: ProviderError) -> Error {
    if matches!(error, ProviderError::Unauthorized) {
        repository.app.forget(repository.installation);
    }
    credentials::provider_failed(VcsProvider::GitHub, error)
}

/// Reads a GitHub id of a row.
pub(super) fn number(text: &str) -> Result<u64, Error> {
    text.parse()
        .map_err(|_| Error::Internal(format!("the GitHub id {text:?} is not a number")))
}

/// Reads the permission of the login of a person. A level that GitHub does not document does not
/// tell the access. When the answer is not about this person, reads their login now, and tries one
/// more time with a new one.
async fn read(
    ctx: &IntegrationContext,
    token: &Hidden,
    full_name: &str,
    person: &GitHubPerson,
) -> Result<Access, ProviderError> {
    let mut person = person.clone();
    for _ in 0..TRIES {
        // Take an answer about the person.
        match people::permission(&ctx.clients, token, full_name, &person.login).await {
            Ok(found) if found.person == Some(person.id) => {
                return Ok(match found.level.as_str() {
                    "none" => Access::Ended,
                    level @ ("read" | "write" | "admin") => Access::Given {
                        admin: level == "admin",
                        person,
                    },
                    _ => Access::Unknown,
                });
            }
            Ok(_) | Err(ProviderError::NotFound) => {}
            Err(error) => return Err(error),
        }

        // Find the login of the person now. A deleted account has no access.
        match people::person_of(&ctx.clients, token, person.id).await {
            Ok(now) if now.login == person.login => return Ok(Access::Unknown),
            Ok(now) => person.login = now.login,
            Err(ProviderError::NotFound) => return Ok(Access::Ended),
            Err(error) => return Err(error),
        }
    }
    Ok(Access::Unknown)
}
