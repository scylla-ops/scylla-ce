//! The access of a person to a repository on GitHub now, asked with a token of the installation
//! that can only read the metadata of this repository.

use scylla_domain::integrations::connections::GitHubPerson;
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
    let scope = TokenScope::default()
        .repository(repository.id)
        .permission("metadata", "read");
    let token = repository
        .app
        .installation_token(repository.installation, &scope)
        .await;
    let answer = match token {
        Ok(token) => read(ctx, &token.token, repository.full_name, person).await,
        Err(error) => Err(error),
    };
    answer.map_err(|error| {
        if matches!(error, ProviderError::Unauthorized) {
            repository.app.forget(repository.installation);
        }
        credentials::provider_failed(VcsProvider::GitHub, error)
    })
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
