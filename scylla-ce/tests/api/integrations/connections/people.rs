//! The tests of the people of a GitHub connection: a second person who connects the same account,
//! a person whose access ended, a taken connection and a suspended installation.

use scylla_domain::identity::actors::ActorId;
use scylla_testkit::{text, FakeProvider, GrantRow, LinkRow, TestApp, GITHUB_PERSON};
use serde_json::json;
use sqlx::PgPool;

use super::{app_with_fake, permissions};

/// A second person of the tests.
const SECOND: (i64, &str) = (9002, "octo-friend");

/// The repositories of the installation 7 of `acme`.
const REPOSITORIES: [(u64, &str, bool); 3] = [
    (1, "acme/api", true),
    (2, "acme/web", true),
    (3, "acme/ops", true),
];

/// Makes the row of a grant.
fn grant(repository: &str, person: (i64, &str), lost: bool) -> GrantRow {
    GrantRow {
        repository: repository.to_owned(),
        person: person.0,
        login: person.1.to_owned(),
        lost,
    }
}

/// Connects the installation 7 of `acme` as a collaborator, and returns the connection.
async fn connect_as(
    (app, fake): (&TestApp, &FakeProvider),
    owner: ActorId,
    person: (i64, &str),
    accessible: &[(u64, &str)],
) -> String {
    let workspace = app.workspace_of(owner).await.to_string();
    fake.answer_github_collaborator((7, "acme"), &REPOSITORIES, person, accessible);
    let made = app.install_github(owner, &workspace, 7).await.unwrap();
    text(&made.id).to_owned()
}

/// A second collaborator adds their repositories to the connection, and removes none. A
/// repository of the two stays with the first one.
#[sqlx::test(migrations = false)]
async fn a_second_collaborator_adds_their_repositories(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let owner = app.user().await;
    let both = (&app, &fake);
    let first = [(1, "acme/api")];
    let connection = connect_as(both, owner, GITHUB_PERSON, &first).await;

    // when
    let second = [(1, "acme/api"), (2, "acme/web")];
    let again = connect_as(both, owner, SECOND, &second).await;

    // then
    assert_eq!(again, connection);
    let grants = app.grants_of(&connection).await;
    let wanted = [grant("1", GITHUB_PERSON, false), grant("2", SECOND, false)];
    assert_eq!(grants, wanted);
    assert_eq!(app.connection_repositories(&connection).await, (2, false));
}

/// A collaborator who connects the account of a connection with an administrator does not remove
/// this administrator. The administrator who lost their role removes themselves.
#[sqlx::test(migrations = false)]
async fn a_collaborator_keeps_the_administrator_of_the_connection(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let owner = app.user().await;
    let workspace = app.workspace_of(owner).await.to_string();
    fake.answer_github_install(7, "acme", permissions(), &REPOSITORIES);
    let made = app.install_github(owner, &workspace, 7).await.unwrap();
    let connection = text(&made.id).to_owned();
    let mine = [(1, "acme/api")];

    // when
    connect_as((&app, &fake), owner, SECOND, &mine).await;
    let kept = app.connection_admin(&connection).await;
    connect_as((&app, &fake), owner, GITHUB_PERSON, &mine).await;
    let removed = app.connection_admin(&connection).await;

    // then
    assert_eq!(kept, Some(GITHUB_PERSON.0));
    assert_eq!(removed, None);
}

/// A person who connects the account again with less access ends their own grants, and the link of
/// a repository that they lost stops. A person with access to it then connects the account: they
/// take the lost grant, and the link is active again.
#[sqlx::test(migrations = false)]
async fn a_new_connect_ends_and_restores_the_grants(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let owner = app.user().await;
    let project = app.create_project(owner, "API").await.unwrap();
    let project = text(&project.id).to_owned();
    let both = (&app, &fake);
    let all = [(1, "acme/api"), (2, "acme/web")];
    let connection = connect_as(both, owner, GITHUB_PERSON, &all).await;
    let link = LinkRow {
        project: &project,
        connection: &connection,
        external_id: "2",
        full_name: "acme/web",
        default_branch: "main",
    };
    app.insert_repository_link(&link).await;

    // when
    connect_as(both, owner, GITHUB_PERSON, &all[..1]).await;
    let lost = app.grants_of(&connection).await;
    let stopped = app.link_mode(&project).await;
    connect_as(both, owner, SECOND, &all[1..]).await;
    let taken = app.grants_of(&connection).await;
    let restored = app.link_mode(&project).await;

    // then
    let one = grant("1", GITHUB_PERSON, false);
    assert_eq!(lost, [one.clone(), grant("2", GITHUB_PERSON, true)]);
    assert_eq!(
        (stopped.state.as_str(), stopped.reason.as_str()),
        ("needs_attention", "REPOSITORY_NOT_VISIBLE")
    );
    assert_eq!(taken, [one, grant("2", SECOND, false)]);
    assert_eq!(restored.state, "active");
}

/// A new installation that takes over a stopped connection keeps the person who connects it.
#[sqlx::test(migrations = false)]
async fn a_taken_connection_keeps_the_new_person(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let owner = app.user().await;
    let workspace = app.workspace_of(owner).await;
    let old = app
        .insert_github_connection(workspace, owner, 6, "acme")
        .await;
    app.set_connection_state(&old, "disconnected", "APP_UNINSTALLED")
        .await;

    // when
    let mine = [(3, "acme/ops")];
    let taken = connect_as((&app, &fake), owner, SECOND, &mine).await;

    // then
    assert_eq!(taken, old);
    assert_eq!(app.grants_of(&old).await, [grant("3", SECOND, false)]);
    assert_eq!(app.connection_repositories(&old).await, (1, false));
}

/// A collaborator who takes over a stopped connection does not get the access of its former
/// administrator, who still administers the account.
#[sqlx::test(migrations = false)]
async fn a_taken_connection_loses_its_administrator(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let owner = app.user().await;
    let project = app.create_project(owner, "API").await.unwrap();
    let project = text(&project.id).to_owned();
    let workspace = app.workspace_of(owner).await;
    let old = app.insert_github_connection(workspace, owner, 6, "acme");
    let old = old.await;
    app.set_connection_admin(&old).await;
    app.set_connection_state(&old, "disconnected", "APP_UNINSTALLED")
        .await;
    fake.replace_github_permission("acme/api", GITHUB_PERSON, "admin");

    // when
    let mine = [(3, "acme/ops")];
    let taken = connect_as((&app, &fake), owner, SECOND, &mine).await;
    let listed = app.list_connection_repositories(owner, &project, &taken, "", 0, "");
    let listed = listed.await.unwrap().repositories;

    // then
    assert_eq!(taken, old);
    assert_eq!(app.connection_admin(&taken).await, None);
    let names: Vec<&str> = listed
        .iter()
        .map(|found| found.full_name.as_str())
        .collect();
    assert_eq!(names, ["acme/ops"]);
}

/// A new installation that takes over a connection from before the rule stops the link of a
/// repository that the new person cannot access. A person with access to it starts it again.
#[sqlx::test(migrations = false)]
async fn a_taken_connection_stops_a_link_with_no_access(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let owner = app.user().await;
    let workspace = app.workspace_of(owner).await;
    let old = app.insert_github_connection(workspace, owner, 6, "acme");
    let old = old.await;
    let mut projects = Vec::new();
    for (id, name) in [("1", "acme/api"), ("3", "acme/ops")] {
        let project = app.create_project(owner, name).await.unwrap();
        let project = text(&project.id).to_owned();
        let link = LinkRow {
            project: &project,
            connection: &old,
            external_id: id,
            full_name: name,
            default_branch: "main",
        };
        app.insert_repository_link(&link).await;
        projects.push(project);
    }
    app.set_connection_state(&old, "disconnected", "APP_UNINSTALLED")
        .await;
    let both = (&app, &fake);

    // when
    connect_as(both, owner, SECOND, &[(3, "acme/ops")]).await;
    let stopped = app.link_mode(&projects[0]).await;
    let kept = app.link_mode(&projects[1]).await;
    connect_as(both, owner, GITHUB_PERSON, &[(1, "acme/api")]).await;
    let restored = app.link_mode(&projects[0]).await;

    // then
    assert_eq!(
        (stopped.state.as_str(), stopped.reason.as_str()),
        ("needs_attention", "REPOSITORY_NOT_VISIBLE")
    );
    assert_eq!(kept.state, "active");
    assert_eq!(restored.state, "active");
    let wanted = [grant("1", GITHUB_PERSON, false), grant("3", SECOND, false)];
    assert_eq!(app.grants_of(&old).await, wanted);
}

/// A suspended installation gives no list of repositories: a new connect keeps the grants.
#[sqlx::test(migrations = false)]
async fn a_suspended_installation_keeps_its_grants(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let owner = app.user().await;
    let workspace = app.workspace_of(owner).await.to_string();
    let mine = [(1, "acme/api")];
    let connection = connect_as((&app, &fake), owner, GITHUB_PERSON, &mine).await;
    let suspended = json!({
        "id": 7,
        "account": { "id": 1007, "login": "acme", "avatar_url": null, "type": "Organization" },
        "repository_selection": "selected",
        "permissions": permissions(),
        "suspended_at": "2026-11-01T10:00:00Z",
    });
    fake.replace("GET", "/app/installations/7", 200, suspended);
    fake.replace_github_access(7, &[]);

    // when
    app.install_github(owner, &workspace, 7).await.unwrap();

    // then
    let grants = app.grants_of(&connection).await;
    assert_eq!(grants, [grant("1", GITHUB_PERSON, false)]);
}
