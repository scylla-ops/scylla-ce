//! The tests of the access of a person at the checkout of a job: the person of the repository
//! still has it, lost it, renamed or deleted their account, or GitHub does not answer.

use std::time::Duration;

use scylla_proto::agents::v1::Dispatch;
use scylla_proto::pipelines::v1::git_ref::Kind;
use scylla_proto::pipelines::v1::{Job, JobStatus};
use scylla_testkit::{text, FakeProvider, GrantRow, TestApp, GITHUB_PERSON};
use serde_json::json;
use sqlx::PgPool;

use super::{app_with, github, job_when, linked, Linked};

/// The route of the permission of the person on the repository.
pub(super) const PERMISSION: &str = "/repos/octo/app/collaborators/octo-dev/permission";

/// A linked project whose repository comes from the access of a person.
pub(super) struct Setup {
    /// The server.
    pub(super) app: TestApp,
    /// The fake GitHub.
    pub(super) fake: FakeProvider,
    /// The project.
    pub(super) linked: Linked,
    /// The connection.
    pub(super) connection: String,
}

/// Makes a project linked to `octo/app`, with the grant of `GITHUB_PERSON`.
pub(super) async fn setup(pool: PgPool) -> Setup {
    let fake = FakeProvider::start().await;
    github(&fake);
    let app = app_with(pool, &fake).await;
    let linked = linked(&app, "github", None).await;
    let link = app.get_repository_link(linked.owner, &linked.project).await;
    let connection = text(&link.unwrap().expect("a link").connection_id).to_owned();
    app.insert_grant(&connection, "7", GITHUB_PERSON).await;
    fake.replace_github_person(GITHUB_PERSON);
    fake.replace_github_permission("octo/app", GITHUB_PERSON, "read");
    Setup {
        app,
        fake,
        linked,
        connection,
    }
}

impl Setup {
    /// Runs a job on the branch `main` with a new runner. Returns its dispatch, or the job when it
    /// failed at its dispatch.
    pub(super) async fn run(&self) -> Result<Dispatch, Box<Job>> {
        let (app, linked) = (&self.app, &self.linked);
        let main = Kind::Branch("main".to_owned());
        let job = app.run_pipeline_on(linked.owner, &linked.pipeline, main);
        let job = text(&job.await.unwrap().id).to_owned();
        let mut runner = app
            .runner_with(linked.owner, linked.workspace, &["checkout"])
            .await;
        if let Some(dispatch) = runner.dispatch_in(Duration::from_secs(3)).await {
            return Ok(dispatch);
        }
        let failed = |job: &Job| job.status == JobStatus::Failed as i32;
        Err(Box::new(job_when(app, linked.owner, &job, failed).await))
    }

    /// Returns the grant of the repository.
    pub(super) async fn grant(&self) -> GrantRow {
        self.app.grants_of(&self.connection).await.remove(0)
    }

    /// Returns the state and the reason of the link.
    pub(super) async fn link(&self) -> (String, String) {
        let mode = self.app.link_mode(&self.linked.project).await;
        (mode.state, mode.reason)
    }

    /// Returns `true` when the server asked for a token that reads the code.
    fn asked_for_code(&self) -> bool {
        let asked = self
            .fake
            .requests_to("POST", "/app/installations/42/access_tokens");
        let scope = json!({ "repository_ids": [7], "permissions": { "contents": "read" } });
        asked.last().is_some_and(|request| request.body == scope)
    }
}

/// Returns the state of a link that stopped.
pub(super) fn stopped() -> (String, String) {
    (
        "needs_attention".to_owned(),
        "REPOSITORY_NOT_VISIBLE".to_owned(),
    )
}

/// Returns the state of a link that serves.
pub(super) fn active() -> (String, String) {
    ("active".to_owned(), String::new())
}

/// A person who still has access gives the checkout, after one check.
#[sqlx::test(migrations = false)]
async fn a_checkout_checks_the_access_of_the_person(pool: PgPool) {
    // given
    let setup = setup(pool).await;

    // when
    let dispatch = setup.run().await;

    // then
    assert!(dispatch.expect("a dispatch").checkout.is_some());
    assert_eq!(setup.fake.requests_to("GET", PERMISSION).len(), 1);
    assert_eq!(setup.link().await, active());
}

/// A person who lost the access stops the checkout: the job fails with the reason, no token reads
/// the code, the grant ends and the link needs a person.
#[sqlx::test(migrations = false)]
async fn a_checkout_stops_when_the_person_lost_the_access(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    setup
        .fake
        .replace_github_permission("octo/app", GITHUB_PERSON, "none");

    // when
    let failed = setup.run().await.expect_err("a failed job");

    // then
    let error = "the checkout cannot start: the connection cannot see this repository";
    assert_eq!(failed.error, error);
    assert!(!setup.asked_for_code());
    assert!(setup.grant().await.lost);
    assert_eq!(setup.link().await, stopped());
}

/// A person who deleted their GitHub account has no access any more.
#[sqlx::test(migrations = false)]
async fn a_checkout_stops_when_the_github_account_is_deleted(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let gone = json!({ "message": "Not Found" });
    setup.fake.replace("GET", PERMISSION, 404, gone.clone());
    setup.fake.replace("GET", "/user/9001", 404, gone);

    // when
    let failed = setup.run().await;

    // then
    assert!(failed.is_err(), "{failed:?}");
    assert!(!setup.asked_for_code());
    assert!(setup.grant().await.lost);
    assert_eq!(setup.link().await, stopped());
}

/// A person who changed their login on GitHub keeps the access, and the grant takes the new login.
/// The old login can be the login of another person: its answer does not count.
#[sqlx::test(migrations = false)]
async fn a_checkout_continues_when_the_person_has_a_new_login(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let other = json!({ "permission": "none", "user": { "id": 5, "login": "octo-dev" } });
    setup.fake.replace("GET", PERMISSION, 200, other);
    let renamed = (GITHUB_PERSON.0, "octo-new");
    setup.fake.replace_github_person(renamed);
    setup
        .fake
        .replace_github_permission("octo/app", renamed, "write");

    // when
    let dispatch = setup.run().await;

    // then
    assert!(dispatch.is_ok(), "{dispatch:?}");
    assert_eq!(setup.grant().await.login, "octo-new");
    assert_eq!(setup.link().await, active());
}

/// An answer that does not tell the access, or a failure of GitHub, refuses this checkout only:
/// the grant and the link stay.
#[sqlx::test(migrations = false)]
async fn a_checkout_with_no_answer_of_github_keeps_the_link(pool: PgPool) {
    // given
    let setup = setup(pool).await;

    // when
    let mut runs = Vec::new();
    for status in [404, 502] {
        setup
            .fake
            .refuse_github_permission("octo/app", GITHUB_PERSON.1, status);
        runs.push((status, setup.run().await, setup.asked_for_code()));
    }

    // then
    for (status, run, code) in runs {
        assert!(run.is_err(), "{status}: {run:?}");
        assert!(!code, "{status}");
    }
    assert!(!setup.grant().await.lost);
    assert_eq!(setup.link().await, active());
}

/// A permission level that GitHub does not document does not tell the access: it refuses this
/// checkout only.
#[sqlx::test(migrations = false)]
async fn a_checkout_with_an_unknown_level_is_refused(pool: PgPool) {
    // given
    let setup = setup(pool).await;

    // when
    let mut runs = Vec::new();
    for level in ["", "other"] {
        setup
            .fake
            .replace_github_permission("octo/app", GITHUB_PERSON, level);
        runs.push((level, setup.run().await, setup.asked_for_code()));
    }

    // then
    for (level, run, code) in runs {
        assert!(run.is_err(), "{level:?}: {run:?}");
        assert!(!code, "{level:?}");
    }
    assert!(!setup.grant().await.lost);
    assert_eq!(setup.link().await, active());
}

/// A repository with no grant, whose authors have no GitHub account in Scylla: its checkouts
/// continue during the wait for a person.
#[sqlx::test(migrations = false)]
async fn a_checkout_continues_while_a_repository_waits_for_a_person(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    sqlx::query("DELETE FROM vcs_repository_grants")
        .execute(&setup.app.pool)
        .await
        .unwrap();

    // when
    let dispatch = setup.run().await;

    // then
    assert!(dispatch.is_ok(), "{dispatch:?}");
    assert!(setup.fake.requests_to("GET", PERMISSION).is_empty());
    assert!(setup.app.access_wait(&setup.linked.project).await.is_some());
}

/// The person who connected the account deletes their Scylla account: the access of the GitHub
/// person still gives the checkout.
#[sqlx::test(migrations = false)]
async fn a_checkout_continues_when_the_scylla_account_is_deleted(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let (admin, author) = (setup.app.admin().await, setup.app.user().await);
    for table in ["vcs_connections", "repository_links"] {
        let update = format!("UPDATE {table} SET created_by = $1");
        sqlx::query(sqlx::AssertSqlSafe(update))
            .bind(author.to_db())
            .execute(&setup.app.pool)
            .await
            .unwrap();
    }

    // when
    let deleted = setup.app.delete_user(admin, &author.to_string()).await;
    let dispatch = setup.run().await;

    // then
    deleted.unwrap();
    assert!(dispatch.is_ok(), "{dispatch:?}");
    assert!(!setup.grant().await.lost);
    assert_eq!(setup.link().await, active());
}
