//! The calls to GitHub about a person: who the person is, the organizations that they administer,
//! the repositories of an installation that they can access, and their access to one repository.

use scylla_domain::integrations::connections::GitHubPerson;
use serde::Deserialize;

use crate::infra::vcs::{Auth, Hidden, ProviderError, VcsClients};

/// The most items of one page of GitHub.
const PAGE: u32 = 100;

/// A user of GitHub.
#[derive(Deserialize)]
struct User {
    /// The id.
    id: i64,
    /// The login.
    login: String,
}

/// The membership of a person in an organization.
#[derive(Deserialize)]
struct Membership {
    /// `active` or `pending`.
    state: String,
    /// `admin`, `member` or `billing_manager`.
    role: String,
    /// The organization.
    organization: Organization,
}

/// An organization of a membership.
#[derive(Deserialize)]
struct Organization {
    /// The id.
    id: i64,
}

/// A repository in the list of a person.
#[derive(Deserialize)]
struct Listed {
    /// The id.
    id: u64,
}

/// The answer of `GET /repos/{owner}/{repo}/collaborators/{username}/permission`.
#[derive(Deserialize)]
struct Answer {
    /// `admin`, `write`, `read` or `none`.
    permission: String,
    /// The person, or `None` for an account that GitHub does not know.
    user: Option<User>,
}

/// The permission of a person on a repository.
pub(crate) struct Permission {
    /// `admin`, `write`, `read` or `none`.
    pub(crate) level: String,
    /// The id of the person of the answer, or `None` for an account that GitHub does not know.
    pub(crate) person: Option<i64>,
}

impl From<User> for GitHubPerson {
    /// Makes the person of a user of GitHub.
    fn from(user: User) -> Self {
        Self {
            id: user.id,
            login: user.login,
        }
    }
}

/// Returns the person of a user token.
pub(crate) async fn person(
    clients: &VcsClients,
    user: &Hidden,
) -> Result<GitHubPerson, ProviderError> {
    let call = clients.github.get("/user").auth(Auth::Bearer(user));
    call.read::<User>().await.map(GitHubPerson::from)
}

/// Returns the person with an id, with their login now. A deleted account gives `NotFound`.
pub(crate) async fn person_of(
    clients: &VcsClients,
    token: &Hidden,
    id: i64,
) -> Result<GitHubPerson, ProviderError> {
    let path = format!("/user/{id}");
    let call = clients.github.get(&path).auth(Auth::Bearer(token));
    call.read::<User>().await.map(GitHubPerson::from)
}

/// Returns `true` when the person of a user token is an active administrator of an organization.
pub(crate) async fn administers(
    clients: &VcsClients,
    user: &Hidden,
    organization: i64,
) -> Result<bool, ProviderError> {
    let memberships: Vec<Membership> = clients
        .github
        .get("/user/memberships/orgs")
        .auth(Auth::Bearer(user))
        .query("state", "active")
        .query("per_page", PAGE)
        .list(None)
        .await?;
    Ok(memberships.iter().any(|item| {
        item.organization.id == organization && item.state == "active" && item.role == "admin"
    }))
}

/// Returns the ids of the repositories of an installation that the person of a user token can
/// access.
pub(crate) async fn repositories(
    clients: &VcsClients,
    user: &Hidden,
    installation: u64,
) -> Result<Vec<String>, ProviderError> {
    let listed: Vec<Listed> = clients
        .github
        .get(&format!("/user/installations/{installation}/repositories"))
        .auth(Auth::Bearer(user))
        .query("per_page", PAGE)
        .list(Some("repositories"))
        .await?;
    Ok(listed.into_iter().map(|item| item.id.to_string()).collect())
}

/// Returns the permission of a login on a repository, from an installation token.
pub(crate) async fn permission(
    clients: &VcsClients,
    token: &Hidden,
    full_name: &str,
    login: &str,
) -> Result<Permission, ProviderError> {
    let path = format!("/repos/{full_name}/collaborators/{login}/permission");
    let call = clients.github.get(&path).auth(Auth::Bearer(token));
    let answer: Answer = call.read().await?;
    Ok(Permission {
        level: answer.permission,
        person: answer.user.map(|user| user.id),
    })
}
