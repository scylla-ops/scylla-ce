//! The tests of the repositories that a GitHub connection gives: those that the person who
//! connects the account can access, or each one for an administrator of the account.

use scylla_domain::identity::actors::ActorId;
use scylla_testkit::{text, FakeProvider, LinkRow, TestApp, GITHUB_PERSON};
use serde_json::json;
use sqlx::PgPool;

use super::{app_with_fake, assert_reason, permissions};

/// The repositories of the installation 7 of `acme`: two private ones and a public one.
const REPOSITORIES: [(u64, &str, bool); 3] = [
    (1, "acme/api", true),
    (2, "acme/web", true),
    (3, "acme/docs", false),
];

/// A workspace with a project, on a server with a fake GitHub.
struct Setup {
    /// The server.
    app: TestApp,
    /// The fake GitHub.
    fake: FakeProvider,
    /// The owner of the workspace.
    owner: ActorId,
    /// The workspace.
    workspace: String,
    /// The project.
    project: String,
}

/// Makes a workspace with a project.
async fn setup(pool: PgPool) -> Setup {
    let (app, fake) = app_with_fake(pool).await;
    let owner = app.user().await;
    let workspace = app.workspace_of(owner).await.to_string();
    let project = app.create_project(owner, "API").await.unwrap();
    let project = text(&project.id).to_owned();
    Setup {
        app,
        fake,
        owner,
        workspace,
        project,
    }
}

impl Setup {
    /// Connects the installation 7, and returns the connection.
    async fn connect(&self) -> String {
        let made = self.app.install_github(self.owner, &self.workspace, 7);
        text(&made.await.unwrap().id).to_owned()
    }

    /// Returns the names of the repositories that a connection gives.
    async fn names(&self, connection: &str) -> Vec<String> {
        let page =
            self.app
                .list_connection_repositories(self.owner, &self.project, connection, "", 0, "");
        let listed = page.await.unwrap().repositories.into_iter();
        listed.map(|repository| repository.full_name).collect()
    }
}

/// A collaborator of one repository connects the account: the connection gives this repository
/// only, and its count tells one repository.
#[sqlx::test(migrations = false)]
async fn a_collaborator_gives_only_their_repositories(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let mine = [(1, "acme/api")];
    setup
        .fake
        .answer_github_collaborator((7, "acme"), &REPOSITORIES, GITHUB_PERSON, &mine);

    // when
    let connection = setup.connect().await;
    let names = setup.names(&connection).await;

    // then
    assert_eq!(names, ["acme/api"]);
    let counted = setup.app.connection_repositories(&connection).await;
    assert_eq!(counted, (1, false));
    assert_eq!(setup.app.connection_admin(&connection).await, None);
    let read = "/user/installations/7/repositories";
    let read = &setup.fake.requests_to("GET", read)[0];
    assert_eq!(read.header("authorization"), Some("Bearer ghu_user"));
}

/// An administrator of the organization gives each repository, also one that comes in the
/// installation later, with no new authorization.
#[sqlx::test(migrations = false)]
async fn an_organization_administrator_gives_each_repository(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let fake = &setup.fake;
    fake.answer_github_install(7, "acme", permissions(), &REPOSITORIES[..2]);
    let connection = setup.connect().await;

    // when
    let before = setup.names(&connection).await;
    fake.answer_github_install(7, "acme", permissions(), &REPOSITORIES);
    let _last = setup.names(&connection).await;
    let after = setup.names(&connection).await;

    // then
    assert_eq!(before, ["acme/api", "acme/web"]);
    assert_eq!(after, ["acme/api", "acme/web", "acme/docs"]);
    let admin = setup.app.connection_admin(&connection).await;
    assert_eq!(admin, Some(GITHUB_PERSON.0));
}

/// The owner of a personal account gives each of its repositories, with no read of the
/// organizations.
#[sqlx::test(migrations = false)]
async fn the_owner_of_a_personal_account_gives_each_repository(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let fake = &setup.fake;
    fake.answer_github_install(7, "octo-dev", permissions(), &REPOSITORIES);
    let found = json!({
        "id": 7,
        "account": {
            "id": GITHUB_PERSON.0, "login": GITHUB_PERSON.1, "avatar_url": null, "type": "User",
        },
        "repository_selection": "all",
        "permissions": permissions(),
        "suspended_at": null,
    });
    fake.replace("GET", "/app/installations/7", 200, found);

    // when
    let connection = setup.connect().await;
    let names = setup.names(&connection).await;

    // then
    assert_eq!(names.len(), 3);
    let counted = setup.app.connection_repositories(&connection).await;
    assert_eq!(counted, (3, true));
    let asked = fake.requests_to("GET", "/user/memberships/orgs");
    assert!(asked.is_empty(), "{asked:?}");
}

/// A member, a person with no membership, and a refused read of the memberships are not a proof:
/// the connection gives only the repositories of the person.
#[sqlx::test(migrations = false)]
async fn a_person_with_no_proof_of_administration_gives_only_their_repositories(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let fake = &setup.fake;
    let mine = [(1, "acme/api")];
    fake.answer_github_collaborator((7, "acme"), &REPOSITORIES, GITHUB_PERSON, &mine);
    let mut listed = Vec::new();

    // when
    for case in ["member", "none", "refused", "admin of another"] {
        let route = "/user/memberships/orgs";
        match case {
            "member" => fake.replace_github_memberships(&[(7, "member")]),
            "none" => fake.replace_github_memberships(&[]),
            "refused" => fake.replace("GET", route, 403, json!({ "message": "refused" })),
            _ => fake.replace_github_memberships(&[(8, "admin")]),
        }
        let connection = setup.connect().await;
        listed.push((case, setup.names(&connection).await));
    }

    // then
    for (case, names) in listed {
        assert_eq!(names, ["acme/api"], "{case}");
    }
}

/// A person who no longer administers the account gives the limited list, and the connection has
/// no administrator any more. A failed check gives an error, and never the full list.
#[sqlx::test(migrations = false)]
async fn a_former_administrator_gives_the_limited_list(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let fake = &setup.fake;
    fake.answer_github_install(7, "acme", permissions(), &REPOSITORIES);
    let connection = setup.connect().await;
    let link = setup
        .app
        .link_repository(setup.owner, &setup.project, &connection, "2");
    link.await.unwrap();

    // when
    fake.refuse_github_permission("acme/api", GITHUB_PERSON.1, 502);
    let page =
        setup
            .app
            .list_connection_repositories(setup.owner, &setup.project, &connection, "", 0, "");
    let failed = page.await;
    let kept = setup.app.connection_admin(&connection).await;
    fake.replace_github_permission("acme/api", GITHUB_PERSON, "write");
    let names = setup.names(&connection).await;

    // then
    assert_reason(failed, "PROVIDER_UNAVAILABLE");
    assert_eq!(kept, Some(GITHUB_PERSON.0));
    assert_eq!(names, ["acme/web"]);
    assert_eq!(setup.app.connection_admin(&connection).await, None);
    let counted = setup.app.connection_repositories(&connection).await;
    assert_eq!(counted, (1, false));
}

/// A connection with no person gives no repository, also not a linked one. When an administrator
/// connects the account, it gives each repository, and the linked one gets a grant.
#[sqlx::test(migrations = false)]
async fn a_connection_with_no_person_gives_no_repository(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let workspace = setup.app.workspace_of(setup.owner).await;
    let old = setup
        .app
        .insert_github_connection(workspace, setup.owner, 7, "acme")
        .await;
    let link = LinkRow {
        project: &setup.project,
        connection: &old,
        external_id: "2",
        full_name: "acme/web",
        default_branch: "main",
    };
    setup.app.insert_repository_link(&link).await;
    setup
        .fake
        .answer_github_install(7, "acme", permissions(), &REPOSITORIES);

    // when
    let before = setup.names(&old).await;
    let connected = setup.connect().await;
    let after = setup.names(&old).await;

    // then
    assert!(before.is_empty(), "{before:?}");
    assert_eq!(connected, old);
    assert_eq!(after.len(), 3);
    let grants = setup.app.grants_of(&old).await;
    assert_eq!(grants.len(), 1);
    assert_eq!(
        (grants[0].repository.as_str(), grants[0].lost),
        ("2", false)
    );
}
