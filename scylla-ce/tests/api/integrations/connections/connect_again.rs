//! The tests of a connect of an account whose connection has linked repositories with no grant, or
//! with a lost one: which links stop, which links start again, and which ones do not change.

use scylla_domain::identity::actors::ActorId;
use scylla_testkit::{text, LinkRow, Role, GITHUB_PERSON};
use serde_json::json;
use sqlx::PgPool;

use super::settle::{grant, setup, Setup};
use super::{assert_reason, permissions};

/// A second person of the tests.
const SECOND: (i64, &str) = (9002, "octo-friend");

/// The repositories of the installation 42 of `octo`.
const REPOSITORIES: [(u64, &str, bool); 2] = [(7, "octo/app", true), (8, "octo/web", true)];

impl Setup {
    /// Connects the account as `caller`, with the GitHub account of a collaborator who can access
    /// the repositories of `accessible`.
    async fn connect(&self, caller: ActorId, person: (i64, &str), accessible: &[(u64, &str)]) {
        let fake = &self.fake;
        fake.answer_github_collaborator((42, "octo"), &REPOSITORIES, person, accessible);
        self.install(caller).await;
    }

    /// Connects the installation 42 as `caller`.
    async fn install(&self, caller: ActorId) {
        let workspace = self.app.workspace_of(self.owner).await.to_string();
        let made = self.app.install_github(caller, &workspace, 42).await;
        assert_eq!(text(&made.unwrap().id), self.connection);
    }

    /// Returns the state of the link of the project.
    async fn state(&self) -> String {
        self.app.link_mode(&self.project).await.state
    }
}

/// The author of the connection connects the account again with no access to the linked repository:
/// the link stops, and they cannot link the repository to another project. The connect with an
/// account that has access starts the link again.
#[sqlx::test(migrations = false)]
async fn the_author_with_no_access_stops_the_link(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    let other = app.create_project(setup.owner, "Web").await.unwrap();
    let other = text(&other.id).to_owned();
    setup.fake.answer_github_app_hook(true);

    // when
    let web = [(8, "octo/web")];
    setup.connect(setup.owner, GITHUB_PERSON, &web).await;
    let stopped = app.link_mode(&setup.project).await;
    let refused = app.link_repository(setup.owner, &other, &setup.connection, "7");
    let refused = refused.await;
    let read = setup.read().await;
    setup.connect(setup.owner, SECOND, &[(7, "octo/app")]).await;

    // then
    assert_eq!(stopped.state, "needs_attention");
    assert_eq!(stopped.reason, "REPOSITORY_NOT_VISIBLE");
    assert_reason(refused, "REPOSITORY_NOT_VISIBLE");
    assert_reason(read, "REPOSITORY_NOT_VISIBLE");
    assert_eq!(setup.state().await, "active");
    assert_eq!(setup.grants().await[0], grant(SECOND, false));
}

/// The author connects the account with one GitHub account, and signs in to Scylla with another one
/// that can access the linked repository: this account gives it, and the link stays active.
#[sqlx::test(migrations = false)]
async fn the_sign_in_of_the_author_keeps_the_link(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let identity = setup.app.insert_identity("github", setup.owner, "9001");
    identity.await;

    // when
    setup.connect(setup.owner, SECOND, &[]).await;

    // then
    assert_eq!(setup.state().await, "active");
    assert_eq!(setup.grants().await, [grant(GITHUB_PERSON, false)]);
}

/// A connect by another member with no access, and a search that GitHub did not answer, stop no link.
#[sqlx::test(migrations = false)]
async fn a_connect_that_proves_nothing_keeps_the_link(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    let member = app.user().await;
    let workspace = app.workspace_of(setup.owner).await.to_string();
    let role = Role::on("workspace", &workspace, "admin");
    let member_id = member.to_string();
    let given = app.grant_role(setup.owner, role, &member_id);
    given.await.unwrap();

    // when
    setup.connect(member, SECOND, &[(8, "octo/web")]).await;
    let other = setup.state().await;
    app.insert_identity("github", setup.owner, "9001").await;
    let fake = &setup.fake;
    fake.answer_github_collaborator((42, "octo"), &REPOSITORIES, SECOND, &[]);
    fake.refuse_github_permission("octo/app", GITHUB_PERSON.1, 502);
    setup.install(setup.owner).await;

    // then
    assert_eq!(other, "active");
    assert_eq!(setup.state().await, "active");
    let grants = setup.grants().await;
    assert!(grants.iter().all(|grant| grant.repository != "7"));
}

/// An administrator who connects a suspended installation starts the link that a lost grant stopped.
/// A link whose repository left the installation has no lost grant: it stays stopped.
#[sqlx::test(migrations = false)]
async fn an_administrator_of_a_suspended_installation_starts_the_lost_links(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    let other = app.create_project(setup.owner, "Web").await.unwrap();
    let other = text(&other.id).to_owned();
    let link = LinkRow {
        project: &other,
        connection: &setup.connection,
        external_id: "8",
        full_name: "octo/web",
        default_branch: "main",
    };
    app.insert_repository_link(&link).await;
    app.insert_grant(&setup.connection, "7", SECOND).await;
    for update in [
        "UPDATE vcs_repository_grants SET lost_at = now()",
        "UPDATE repository_links
         SET state = 'needs_attention', state_reason = 'REPOSITORY_NOT_VISIBLE'",
    ] {
        sqlx::query(update).execute(&app.pool).await.unwrap();
    }
    let fake = &setup.fake;
    fake.answer_github_install(42, "octo", permissions(), &REPOSITORIES);
    let suspended = json!({
        "id": 42,
        "account": { "id": 1042, "login": "octo", "avatar_url": null, "type": "Organization" },
        "repository_selection": "selected",
        "permissions": permissions(),
        "suspended_at": "2026-11-01T10:00:00Z",
    });
    fake.replace("GET", "/app/installations/42", 200, suspended);

    // when
    setup.install(setup.owner).await;

    // then
    assert_eq!(setup.state().await, "active");
    assert_eq!(setup.grants().await[0], grant(GITHUB_PERSON, false));
    assert_eq!(app.link_mode(&other).await.state, "needs_attention");
}

/// GitHub gets no question about the account that connects: its list tells that it cannot access the
/// linked repository, and the link stops.
#[sqlx::test(migrations = false)]
async fn the_account_that_connects_gets_no_second_question(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let identity = setup.app.insert_identity("github", setup.owner, "9001");
    identity.await;

    // when
    let web = [(8, "octo/web")];
    setup.connect(setup.owner, GITHUB_PERSON, &web).await;

    // then
    assert_eq!(setup.state().await, "needs_attention");
    assert_eq!(setup.asked(), 0);
}

/// A connect looks for the person of each linked repository, also when there are more of them than it
/// asks for at the same time.
#[sqlx::test(migrations = false)]
async fn a_connect_looks_for_the_person_of_each_repository(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    app.insert_identity("github", setup.owner, "9001").await;
    let mut links = Vec::new();
    for id in 10..18 {
        let full_name = format!("octo/app-{id}");
        let project = app.create_project(setup.owner, &full_name).await.unwrap();
        let project = text(&project.id).to_owned();
        let link = LinkRow {
            project: &project,
            connection: &setup.connection,
            external_id: &id.to_string(),
            full_name: &full_name,
            default_branch: "main",
        };
        app.insert_repository_link(&link).await;
        let (level, state) = match id % 2 {
            0 => ("read", "active"),
            _ => ("none", "needs_attention"),
        };
        let fake = &setup.fake;
        fake.replace_github_permission(&full_name, GITHUB_PERSON, level);
        links.push((project, state));
    }

    // when
    setup.connect(setup.owner, SECOND, &[]).await;

    // then
    for (project, state) in links {
        assert_eq!(app.link_mode(&project).await.state, state);
    }
}
