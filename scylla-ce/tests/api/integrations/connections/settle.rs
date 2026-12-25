//! The tests of the search of the person who gives a linked repository with no grant: the author of
//! the connection or of the link, with the GitHub account of their sign-in.

use scylla_domain::identity::actors::ActorId;
use scylla_proto::integrations::v1::{GitRefKind, ListRefsResponse};
use scylla_testkit::{text, FakeProvider, GrantRow, LinkRow, TestApp, GITHUB_PERSON};
use serde_json::json;
use sqlx::PgPool;
use tonic::Status;

use super::{app_with_fake, assert_reason};

/// The route of the permission of `GITHUB_PERSON` on the linked repository.
const PERMISSION: &str = "/repos/octo/app/collaborators/octo-dev/permission";

/// A project linked to the repository 7, `octo/app`, with no grant.
pub(super) struct Setup {
    /// The server, with the fake GitHub as an identity provider `github`.
    pub(super) app: TestApp,
    /// The fake GitHub: `GITHUB_PERSON` can read the repository.
    pub(super) fake: FakeProvider,
    /// The owner of the workspace, who made the connection and the link.
    pub(super) owner: ActorId,
    /// The project.
    pub(super) project: String,
    /// The connection.
    pub(super) connection: String,
}

/// Makes a linked project with no grant.
pub(super) async fn setup(pool: PgPool) -> Setup {
    // Make the project and its link.
    let (app, fake) = app_with_fake(pool).await;
    let owner = app.user().await;
    let workspace = app.workspace_of(owner).await;
    let project = app.create_project(owner, "API").await.unwrap();
    let project = text(&project.id).to_owned();
    let connection = app.insert_github_connection(workspace, owner, 42, "octo");
    let connection = connection.await;
    let link = LinkRow {
        project: &project,
        connection: &connection,
        external_id: "7",
        full_name: "octo/app",
        default_branch: "main",
    };
    app.insert_repository_link(&link).await;

    // Program the fake GitHub.
    app.add_github_provider("github", &format!("{}/", fake.url()), "client", "secret")
        .await;
    fake.answer_github_refs(42, "octo/app", &[("main", "a1")], &[]);
    fake.replace_github_person(GITHUB_PERSON);
    fake.replace_github_permission("octo/app", GITHUB_PERSON, "read");
    Setup {
        app,
        fake,
        owner,
        project,
        connection,
    }
}

impl Setup {
    /// Reads the branches of the linked repository.
    pub(super) async fn read(&self) -> Result<ListRefsResponse, Status> {
        let branch = GitRefKind::Branch;
        let read = self
            .app
            .list_refs(self.owner, &self.project, branch, "", 0, "");
        read.await
    }

    /// Returns the grants of the connection.
    pub(super) async fn grants(&self) -> Vec<GrantRow> {
        self.app.grants_of(&self.connection).await
    }

    /// Returns the number of the reads of the permission of `GITHUB_PERSON`.
    pub(super) fn asked(&self) -> usize {
        self.fake.requests_to("GET", PERMISSION).len()
    }
}

/// Makes the grant of the repository 7 for a person.
pub(super) fn grant(person: (i64, &str), lost: bool) -> GrantRow {
    GrantRow {
        repository: "7".to_owned(),
        person: person.0,
        login: person.1.to_owned(),
        lost,
    }
}

/// The author of the connection signs in with a GitHub account that can read the repository: the
/// first read makes the grant, with no action of a person. The second read does not ask GitHub.
#[sqlx::test(migrations = false)]
async fn the_author_of_the_connection_gives_the_repository(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    setup
        .app
        .insert_identity("github", setup.owner, "9001")
        .await;

    // when
    let first = setup.read().await;
    let second = setup.read().await;

    // then
    assert!(first.is_ok() && second.is_ok(), "{first:?} {second:?}");
    assert_eq!(setup.grants().await, [grant(GITHUB_PERSON, false)]);
    assert_eq!(setup.asked(), 1);
    let counted = setup.app.connection_repositories(&setup.connection).await;
    assert_eq!(counted, (1, false));
    assert_eq!(setup.app.connection_admin(&setup.connection).await, None);
    assert_eq!(setup.app.access_wait(&setup.project).await, None);
}

/// The author of the link gives the repository when the account of the author of the connection has
/// no access.
#[sqlx::test(migrations = false)]
async fn the_author_of_the_link_gives_the_repository(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    let author = app.user().await;
    sqlx::query("UPDATE repository_links SET created_by = $1")
        .bind(author.to_db())
        .execute(&app.pool)
        .await
        .unwrap();
    let second = (9002, "octo-friend");
    app.insert_identity("github", setup.owner, "9001").await;
    app.insert_identity("github", author, "9002").await;
    let known = json!({ "id": second.0, "login": second.1 });
    setup.fake.replace("GET", "/user/9002", 200, known);
    for (person, level) in [(GITHUB_PERSON, "none"), (second, "write")] {
        setup
            .fake
            .replace_github_permission("octo/app", person, level);
    }

    // when
    let read = setup.read().await;

    // then
    assert!(read.is_ok(), "{read:?}");
    assert_eq!(setup.asked(), 1);
    assert_eq!(setup.grants().await, [grant(second, false)]);
}

/// The login of the account comes from its id, so an account with a new login gives the repository.
#[sqlx::test(migrations = false)]
async fn a_renamed_account_gives_the_repository(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let identity = setup.app.insert_identity("github", setup.owner, "9001");
    identity.await;
    let renamed = (GITHUB_PERSON.0, "octo-new");
    setup.fake.replace_github_person(renamed);
    setup
        .fake
        .replace_github_permission("octo/app", renamed, "admin");

    // when
    let read = setup.read().await;

    // then
    assert!(read.is_ok(), "{read:?}");
    assert_eq!(setup.grants().await, [grant(renamed, false)]);
    assert_eq!(setup.app.connection_admin(&setup.connection).await, None);
}

/// An account of another GitHub, or of an OIDC provider, with the same id proves nothing: GitHub
/// gets no question, and the reads continue.
#[sqlx::test(migrations = false)]
async fn an_account_of_another_provider_proves_nothing(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    app.add_github_provider("other", "https://github.example", "client", "secret")
        .await;
    app.add_oidc_provider("oidc", setup.fake.url(), "client", None, true)
        .await;
    for slug in ["other", "oidc"] {
        app.insert_identity(slug, setup.owner, "9001").await;
    }

    // when
    let read = setup.read().await;

    // then
    assert!(read.is_ok(), "{read:?}");
    assert_eq!(setup.asked(), 0);
    assert!(setup.fake.requests_to("GET", "/user/9001").is_empty());
    assert!(setup.grants().await.is_empty());
}

/// An account with no access, and a deleted account, make no grant. The reads continue, with one
/// search each 5 minutes.
#[sqlx::test(migrations = false)]
async fn an_account_with_no_access_makes_no_grant(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let identity = setup.app.insert_identity("github", setup.owner, "9001");
    identity.await;
    let fake = &setup.fake;
    fake.replace_github_permission("octo/app", GITHUB_PERSON, "none");

    // when
    let refused = setup.read().await;
    let again = setup.read().await;
    let asked = setup.asked();
    let gone = json!({ "message": "Not Found" });
    fake.replace("GET", "/user/9001", 404, gone);
    setup.app.set_access_wait(&setup.project, Some(3)).await;
    let deleted = setup.read().await;

    // then
    for read in [refused, again, deleted] {
        assert!(read.is_ok(), "{read:?}");
    }
    assert_eq!(asked, 1);
    assert_eq!(setup.asked(), 1);
    assert_eq!(fake.requests_to("GET", "/user/9001").len(), 2);
    assert!(setup.grants().await.is_empty());
}

/// A failure of GitHub decides nothing: the reads continue, and no wait starts.
#[sqlx::test(migrations = false)]
async fn a_failure_of_github_decides_nothing(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let identity = setup.app.insert_identity("github", setup.owner, "9001");
    identity.await;
    setup
        .fake
        .refuse_github_permission("octo/app", GITHUB_PERSON.1, 502);

    // when
    let first = setup.read().await;
    let second = setup.read().await;

    // then
    assert!(first.is_ok() && second.is_ok(), "{first:?} {second:?}");
    assert_eq!(setup.asked(), 1);
    assert!(setup.grants().await.is_empty());
    assert_eq!(setup.app.access_wait(&setup.project).await, None);
}

/// A search does not replace a lost grant: only a new connect of the account does.
#[sqlx::test(migrations = false)]
async fn a_search_keeps_a_lost_grant(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    app.insert_identity("github", setup.owner, "9001").await;
    let second = (9002, "octo-friend");
    app.insert_grant(&setup.connection, "7", second).await;
    sqlx::query("UPDATE vcs_repository_grants SET lost_at = now()")
        .execute(&app.pool)
        .await
        .unwrap();

    // when
    let refused = setup.read().await;

    // then
    assert_reason(refused, "REPOSITORY_NOT_VISIBLE");
    assert_eq!(setup.asked(), 0);
    assert_eq!(setup.grants().await, [grant(second, true)]);
}
