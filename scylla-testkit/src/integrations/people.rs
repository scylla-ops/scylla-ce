//! The people of the fake GitHub: who a user token names, the organizations that they administer,
//! the repositories that they can access, and the rows that keep this access on a connection.
//! Each answer here replaces the last answer of its route.

use std::sync::Arc;

use scylla_domain::identity::actors::ActorId;
use serde_json::{json, Value};
use tokio::sync::Notify;

use super::FakeProvider;
use crate::TestApp;

/// The person of a GitHub token in the tests: an id and a login.
pub const GITHUB_PERSON: (i64, &str) = (9001, "octo-dev");

/// The access of a person to a repository, as a connection keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantRow {
    /// The id of the repository.
    pub repository: String,
    /// The id of the person.
    pub person: i64,
    /// The login of the person.
    pub login: String,
    /// `true` when the access ended.
    pub lost: bool,
}

/// Returns the id of the account of an installation on the fake GitHub.
pub(super) fn github_account_id(installation: u64) -> u64 {
    installation + 1000
}

/// Returns a user of GitHub.
fn user((id, login): (i64, &str)) -> Value {
    json!({ "id": id, "login": login })
}

impl FakeProvider {
    /// Answers the installation `installation` on the organization `account`, with
    /// `repositories`, to the person `person`. The person is a collaborator: they do not
    /// administer the organization, and they can read the repositories of `accessible` only.
    pub fn answer_github_collaborator(
        &self,
        (installation, account): (u64, &str),
        repositories: &[(u64, &str, bool)],
        person: (i64, &str),
        accessible: &[(u64, &str)],
    ) {
        let permissions = json!({
            "checks": "write", "contents": "read", "pull_requests": "read", "metadata": "read",
        });
        self.answer_github_installation((installation, account), permissions, repositories);
        self.replace_github_person(person);
        self.replace_github_memberships(&[]);
        self.replace_github_access(installation, accessible);
        for (_, name, _) in repositories {
            let level = match accessible.iter().any(|(_, known)| known == name) {
                true => "read",
                false => "none",
            };
            self.replace_github_permission(name, person, level);
        }
    }

    /// Answers `GET /user` with a person, and their account by its id.
    pub fn replace_github_person(&self, person: (i64, &str)) {
        self.replace("GET", "/user", 200, user(person));
        self.replace("GET", &format!("/user/{}", person.0), 200, user(person));
    }

    /// Answers the active memberships of the person of the token: the installation of each
    /// organization, and the role of the person.
    pub fn replace_github_memberships(&self, memberships: &[(u64, &str)]) {
        let list = memberships.iter().map(|membership| of_member(*membership));
        let list = Value::Array(list.collect());
        self.replace("GET", "/user/memberships/orgs", 200, list);
    }

    /// Answers the repositories of an installation that the person of the token can access.
    pub fn replace_github_access(&self, installation: u64, repositories: &[(u64, &str)]) {
        let items: Vec<Value> = repositories
            .iter()
            .map(|(id, name)| json!({ "id": id, "full_name": name }))
            .collect();
        let list = json!({ "total_count": items.len(), "repositories": items });
        let path = format!("/user/installations/{installation}/repositories");
        self.replace("GET", &path, 200, list);
    }

    /// Answers the permission of a person on a repository: `admin`, `write`, `read` or `none`.
    pub fn replace_github_permission(&self, full_name: &str, person: (i64, &str), level: &str) {
        let answer = json!({ "permission": level, "user": user(person) });
        self.replace("GET", &permission_path(full_name, person.1), 200, answer);
    }

    /// Refuses the next read of the permission of `GITHUB_PERSON` on a repository with a status, then
    /// answers `read`.
    pub fn refuse_github_permission_once(&self, full_name: &str, status: u16) {
        self.refuse_github_permission(full_name, GITHUB_PERSON.1, status);
        let answer = json!({ "permission": "read", "user": user(GITHUB_PERSON) });
        let path = permission_path(full_name, GITHUB_PERSON.1);
        self.respond("GET", &path, 200, answer, &[]);
    }

    /// Refuses the next read of the permission of `GITHUB_PERSON` on a repository with 502. The second
    /// read gets `read` after `notify_one` on the result, and each later read gets `read` at once.
    pub fn hold_github_permission(&self, full_name: &str) -> Arc<Notify> {
        self.refuse_github_permission(full_name, GITHUB_PERSON.1, 502);
        let answer = json!({ "permission": "read", "user": user(GITHUB_PERSON) });
        let path = permission_path(full_name, GITHUB_PERSON.1);
        let gate = self.respond_at_signal("GET", &path, 200, answer.clone());
        self.respond("GET", &path, 200, answer, &[]);
        gate
    }

    /// Answers the permission of `GITHUB_PERSON` on a repository with the limit of the calls: the
    /// reset is at `reset`, in seconds since 1970.
    pub fn limit_github_permission(&self, full_name: &str, reset: u64) {
        let path = permission_path(full_name, GITHUB_PERSON.1);
        self.remove("GET", &path);
        let reset = reset.to_string();
        let limited = [
            ("x-ratelimit-remaining", "0"),
            ("x-ratelimit-reset", reset.as_str()),
        ];
        let body = json!({ "message": "API rate limit exceeded" });
        self.respond("GET", &path, 403, body, &limited);
    }

    /// Answers the permission of a login on a repository with an error.
    pub fn refuse_github_permission(&self, full_name: &str, login: &str, status: u16) {
        let body = json!({ "message": "refused" });
        self.replace("GET", &permission_path(full_name, login), status, body);
    }
}

impl TestApp {
    /// Makes `GITHUB_PERSON` the administrator of a GitHub connection.
    pub async fn set_connection_admin(&self, connection: &str) {
        sqlx::query(
            "UPDATE vcs_connections SET admin_person_id = $2, admin_person_login = $3
             WHERE id = $1::uuid",
        )
        .bind(connection)
        .bind(GITHUB_PERSON.0)
        .bind(GITHUB_PERSON.1)
        .execute(&self.pool)
        .await
        .expect("set the administrator of a connection");
    }

    /// Returns the id of the administrator of a connection, or `None`.
    pub async fn connection_admin(&self, connection: &str) -> Option<i64> {
        sqlx::query_scalar("SELECT admin_person_id FROM vcs_connections WHERE id = $1::uuid")
            .bind(connection)
            .fetch_one(&self.pool)
            .await
            .expect("read a connection")
    }

    /// Inserts the grant of a repository of a connection, from the access of a person.
    pub async fn insert_grant(&self, connection: &str, repository: &str, person: (i64, &str)) {
        sqlx::query(
            "INSERT INTO vcs_repository_grants (connection_id, external_id, person_id, person_login)
             VALUES ($1::uuid, $2, $3, $4)",
        )
        .bind(connection)
        .bind(repository)
        .bind(person.0)
        .bind(person.1)
        .execute(&self.pool)
        .await
        .expect("insert a grant");
    }

    /// Gives the linked repository of a project the grant of `GITHUB_PERSON`, whose last check is
    /// old, and answers the level of this person there: the next read asks GitHub.
    pub async fn insert_old_grant(&self, fake: &FakeProvider, project: &str, level: &str) {
        let full_name: String = sqlx::query_scalar(
            "WITH kept AS (
                 INSERT INTO vcs_repository_grants (connection_id, external_id, person_id,
                                                    person_login, checked_at)
                 SELECT connection_id, external_id, $2, $3, now() - interval '6 minutes'
                 FROM repository_links WHERE project_id = $1::uuid)
             SELECT full_name FROM repository_links WHERE project_id = $1::uuid",
        )
        .bind(project)
        .bind(GITHUB_PERSON.0)
        .bind(GITHUB_PERSON.1)
        .fetch_one(&self.pool)
        .await
        .expect("insert an old grant");
        fake.replace_github_person(GITHUB_PERSON);
        fake.replace_github_permission(&full_name, GITHUB_PERSON, level);
    }

    /// Links the account with this id at the identity provider `slug` to a user, as a sign-in does.
    pub async fn insert_identity(&self, slug: &str, user: ActorId, subject: &str) {
        sqlx::query(
            "INSERT INTO external_identities (provider_id, subject, user_id)
             SELECT id, $2, $3 FROM identity_providers WHERE slug = $1",
        )
        .bind(slug)
        .bind(subject)
        .bind(user.to_db())
        .execute(&self.pool)
        .await
        .expect("insert an identity");
    }

    /// Makes the search of the person of a link due now. With `days`, the link stops in this number
    /// of days, which can be less than zero.
    pub async fn set_access_wait(&self, project: &str, days: Option<i32>) {
        sqlx::query(
            "UPDATE repository_links
             SET access_checked_at = now() - interval '6 minutes',
                 access_due_at = now() + make_interval(days => $2)
             WHERE project_id = $1::uuid",
        )
        .bind(project)
        .bind(days)
        .execute(&self.pool)
        .await
        .expect("set the wait of a link");
    }

    /// Returns the days until a link that no person gives stops, or `None` for a link that waits
    /// for no person.
    pub async fn access_wait(&self, project: &str) -> Option<f64> {
        sqlx::query_scalar(
            "SELECT (extract(epoch FROM access_due_at - now()) / 86400)::float8
             FROM repository_links WHERE project_id = $1::uuid",
        )
        .bind(project)
        .fetch_one(&self.pool)
        .await
        .expect("read the wait of a link")
    }

    /// Returns the grants of a connection, by the id of the repository.
    pub async fn grants_of(&self, connection: &str) -> Vec<GrantRow> {
        let rows: Vec<(String, i64, String, bool)> = sqlx::query_as(
            "SELECT external_id, person_id, person_login, lost_at IS NOT NULL
             FROM vcs_repository_grants WHERE connection_id = $1::uuid ORDER BY external_id",
        )
        .bind(connection)
        .fetch_all(&self.pool)
        .await
        .expect("read the grants");
        let rows = rows
            .into_iter()
            .map(|(repository, person, login, lost)| GrantRow {
                repository,
                person,
                login,
                lost,
            });
        rows.collect()
    }
}

/// Returns the active membership of a person in the organization of an installation.
pub(super) fn of_member((installation, role): (u64, &str)) -> Value {
    json!({
        "state": "active",
        "role": role,
        "organization": { "id": github_account_id(installation) },
    })
}

/// Returns the route of the permission of a login on a repository.
fn permission_path(full_name: &str, login: &str) -> String {
    format!("/repos/{full_name}/collaborators/{login}/permission")
}
