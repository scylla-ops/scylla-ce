//! The tests of the link of a GitHub repository and the access of a person: a repository that the
//! person cannot access, an access that ended, a failure of GitHub, and the grant of a link.

use scylla_testkit::{text, FakeProvider, TestApp, GITHUB_PERSON};
use sqlx::PgPool;

use super::{app_with_fake, assert_reason, insert_link, project, Project};

/// The repositories of the installation 42 of `octo`.
const REPOSITORIES: [(u64, &str, bool); 2] = [(7, "octo/app", true), (8, "octo/secret", true)];

/// Makes a project with the connection of a collaborator of `octo/app`, the repository 7.
async fn collaborator(pool: PgPool) -> (TestApp, FakeProvider, Project) {
    let (app, fake) = app_with_fake(pool).await;
    let mut project = project(&app, "gitlab").await;
    let mine = [(7, "octo/app")];
    fake.answer_github_collaborator((42, "octo"), &REPOSITORIES, GITHUB_PERSON, &mine);
    fake.answer_github_app_hook(true);
    let workspace = app.workspace_of(project.owner).await.to_string();
    let made = app.install_github(project.owner, &workspace, 42).await;
    project.connection = text(&made.unwrap().id).to_owned();
    (app, fake, project)
}

/// A direct call with the id of a repository that the person cannot access is refused and makes
/// no link. The repository of the person links, after a check of the access now.
#[sqlx::test(migrations = false)]
async fn link_repository_refuses_a_repository_of_another_person(pool: PgPool) {
    // given
    let (app, fake, project) = collaborator(pool).await;
    let link =
        |id: &'static str| app.link_repository(project.owner, &project.id, &project.connection, id);

    // when
    let refused = link("8").await;
    let none = app.get_repository_link(project.owner, &project.id).await;
    let linked = link("7").await;

    // then
    assert_reason(refused, "REPOSITORY_NOT_VISIBLE");
    assert_eq!(none.unwrap(), None);
    assert_eq!(linked.unwrap().full_name, "octo/app");
    let route = "/repos/octo/app/collaborators/octo-dev/permission";
    assert_eq!(fake.requests_to("GET", route).len(), 1);
    let asked = fake.requests_to("POST", "/app/installations/42/access_tokens");
    let scope = serde_json::json!({
        "repository_ids": [7], "permissions": { "metadata": "read" },
    });
    assert!(
        asked.iter().any(|request| request.body == scope),
        "{asked:?}"
    );
}

/// A person who lost the access since the connect links nothing, and their grant ends. A failure
/// of GitHub refuses the link, and the grant stays.
#[sqlx::test(migrations = false)]
async fn link_repository_checks_the_access_now(pool: PgPool) {
    // given
    let (app, fake, project) = collaborator(pool).await;
    let link = || app.link_repository(project.owner, &project.id, &project.connection, "7");

    // when
    fake.refuse_github_permission("octo/app", GITHUB_PERSON.1, 502);
    let failed = link().await;
    let kept = app.grants_of(&project.connection).await;
    fake.replace_github_permission("octo/app", GITHUB_PERSON, "none");
    let refused = link().await;
    let ended = app.grants_of(&project.connection).await;

    // then
    assert_reason(failed, "PROVIDER_UNAVAILABLE");
    assert!(!kept[0].lost);
    assert_reason(refused, "REPOSITORY_NOT_VISIBLE");
    assert!(ended[0].lost);
    let read = app.get_repository_link(project.owner, &project.id).await;
    assert_eq!(read.unwrap(), None);
}

/// The link of a connection with an administrator keeps the grant of this administrator, who
/// must have access to the repository now.
#[sqlx::test(migrations = false)]
async fn link_repository_of_an_administrator_keeps_a_grant(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let project = project(&app, "github").await;
    let permissions = serde_json::json!({ "contents": "read", "metadata": "read" });
    fake.answer_github_install(42, "octo", permissions, &REPOSITORIES);
    fake.answer_github_app_hook(true);
    fake.replace_github_permission("octo/secret", GITHUB_PERSON, "none");
    let link =
        |id: &'static str| app.link_repository(project.owner, &project.id, &project.connection, id);

    // when
    let refused = link("8").await;
    let linked = link("7").await;

    // then
    assert_reason(refused, "REPOSITORY_NOT_VISIBLE");
    assert!(linked.is_ok(), "{linked:?}");
    let grants = app.grants_of(&project.connection).await;
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].repository, "7");
    assert_eq!((grants[0].person, grants[0].lost), (GITHUB_PERSON.0, false));
}

/// The link of an administrator takes the lost grant of its repository, so the link of another
/// project to this repository is active again.
#[sqlx::test(migrations = false)]
async fn link_repository_starts_the_other_links_of_the_repository(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let first = project(&app, "github").await;
    insert_link(&app, &first, "octo/app").await;
    let lost = (9002, "octo-friend");
    app.insert_grant(&first.connection, "7", lost).await;
    for update in [
        "UPDATE vcs_repository_grants SET lost_at = now()",
        "UPDATE repository_links
         SET state = 'needs_attention', state_reason = 'REPOSITORY_NOT_VISIBLE'",
    ] {
        sqlx::query(update).execute(&app.pool).await.unwrap();
    }
    let second = app.create_project(first.owner, "Web").await.unwrap();
    let second = text(&second.id).to_owned();
    let permissions = serde_json::json!({ "contents": "read", "metadata": "read" });
    fake.answer_github_install(42, "octo", permissions, &REPOSITORIES);
    fake.answer_github_app_hook(true);

    // when
    let linked = app.link_repository(first.owner, &second, &first.connection, "7");
    let linked = linked.await;

    // then
    assert!(linked.is_ok(), "{linked:?}");
    let grants = app.grants_of(&first.connection).await;
    assert_eq!((grants[0].person, grants[0].lost), (GITHUB_PERSON.0, false));
    assert_eq!(app.link_mode(&first.id).await.state, "active");
}

/// A linked repository with no grant links to another project only when a person gives it: the
/// author of the connection, with the GitHub account of their sign-in.
#[sqlx::test(migrations = false)]
async fn link_repository_of_a_connection_with_no_person(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let first = project(&app, "gitlab").await;
    let workspace = app.workspace_of(first.owner).await;
    let connection = app.insert_github_connection(workspace, first.owner, 42, "octo");
    let connection = connection.await;
    let first = Project {
        connection: connection.clone(),
        ..first
    };
    insert_link(&app, &first, "octo/app").await;
    let second = app.create_project(first.owner, "Web").await.unwrap();
    let second = text(&second.id).to_owned();
    let permissions = serde_json::json!({ "contents": "read", "metadata": "read" });
    fake.answer_github_install(42, "octo", permissions, &REPOSITORIES);
    fake.answer_github_app_hook(true);
    let link = |id: &'static str| app.link_repository(first.owner, &second, &connection, id);

    // when
    let refused = link("7").await;
    let none = app.get_repository_link(first.owner, &second).await;
    app.add_github_provider("github", fake.url(), "client", "secret")
        .await;
    app.insert_identity("github", first.owner, "9001").await;
    let other = link("8").await;
    let linked = link("7").await;

    // then
    assert_reason(refused, "REPOSITORY_NOT_VISIBLE");
    assert_eq!(none.unwrap(), None);
    assert_reason(other, "REPOSITORY_NOT_VISIBLE");
    assert_eq!(linked.unwrap().full_name, "octo/app");
    let grants = app.grants_of(&connection).await;
    assert_eq!(grants.len(), 1);
    assert_eq!((grants[0].person, grants[0].lost), (GITHUB_PERSON.0, false));
}
