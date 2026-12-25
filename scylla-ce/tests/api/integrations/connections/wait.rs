//! The tests of the wait of a linked repository that no person gives: 14 days with a notice to the
//! owners and the admins, then the end of the link, and its repair.

use scylla_proto::notifications::v1::Notification;
use scylla_testkit::{text, LinkRow, Role, TestApp, GITHUB_PERSON};
use sqlx::PgPool;

use super::settle::{grant, setup, Setup};
use super::{assert_reason, permissions};

/// The person of a grant that names nobody.
const NOBODY: (i64, &str) = (0, "");

/// Returns the state and the reason of the link.
async fn link(setup: &Setup) -> (String, String) {
    let mode = setup.app.link_mode(&setup.project).await;
    (mode.state, mode.reason)
}

/// Returns the day in 14 days, as a notice tells it.
async fn in_14_days(app: &TestApp) -> String {
    sqlx::query_scalar(
        "SELECT to_char((now() + interval '14 days') AT TIME ZONE 'UTC', 'YYYY-MM-DD')",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap()
}

/// Returns the notices of the wait of an inbox.
fn notices(inbox: Vec<Notification>) -> Vec<Notification> {
    let mut inbox = inbox;
    inbox.retain(|row| row.kind == "vcs.access_unproved");
    inbox
}

/// A repository that no person gives keeps its reads for 14 days. The owners and the admins get one
/// notice, with the account and the day of the end. A member gets none.
#[sqlx::test(migrations = false)]
async fn a_repository_that_no_person_gives_waits_with_one_notice(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    let workspace = app.workspace_of(setup.owner).await.to_string();
    let (admin, member) = (app.user().await, app.user().await);
    for (actor, role) in [(admin, "admin"), (member, "member")] {
        let role = Role::on("workspace", &workspace, role);
        let actor = actor.to_string();
        let given = app.grant_role(setup.owner, role, &actor);
        given.await.unwrap();
    }

    // when
    let first = setup.read().await;
    let days = app.access_wait(&setup.project).await.expect("a wait");
    app.set_access_wait(&setup.project, Some(1)).await;
    let last = setup.read().await;

    // then
    assert!(first.is_ok() && last.is_ok(), "{first:?} {last:?}");
    assert!((13.9..=14.0).contains(&days), "{days}");
    assert_eq!(link(&setup).await.0, "active");
    let day = in_14_days(app).await;
    for (actor, reason) in [(setup.owner, "owner"), (admin, "workspace_admin")] {
        let rows = notices(app.inbox(actor).await);
        assert_eq!(rows.len(), 1, "{reason}");
        assert_eq!(rows[0].reason, reason);
        assert_eq!(rows[0].params["account"], "octo");
        assert_eq!(rows[0].params["due_at"], day);
    }
    assert!(notices(app.inbox(member).await).is_empty());
}

/// After the wait, the link stops and its reads are refused. A person with access connects the
/// account again, and the link starts again.
#[sqlx::test(migrations = false)]
async fn a_link_stops_after_the_wait_and_a_connect_starts_it(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    app.set_access_wait(&setup.project, Some(-1)).await;

    // when
    let refused = setup.read().await;
    let stopped = link(&setup).await;
    let lost = setup.grants().await;
    let repositories = [(7, "octo/app", true)];
    let mine = [(7, "octo/app")];
    let fake = &setup.fake;
    fake.answer_github_collaborator((42, "octo"), &repositories, GITHUB_PERSON, &mine);
    let workspace = app.workspace_of(setup.owner).await.to_string();
    let made = app.install_github(setup.owner, &workspace, 42).await;
    let again = setup.read().await;

    // then
    assert_reason(refused, "REPOSITORY_NOT_VISIBLE");
    assert_eq!(stopped.0, "needs_attention");
    assert_eq!(stopped.1, "REPOSITORY_NOT_VISIBLE");
    assert_eq!(lost, [grant(NOBODY, true)]);
    assert!(made.is_ok(), "{made:?}");
    assert_eq!(setup.grants().await, [grant(GITHUB_PERSON, false)]);
    assert_eq!(link(&setup).await.0, "active");
    assert!(again.is_ok(), "{again:?}");
}

/// A proof at the end of the wait keeps the link.
#[sqlx::test(migrations = false)]
async fn a_proof_at_the_end_of_the_wait_keeps_the_link(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    app.set_access_wait(&setup.project, Some(-1)).await;
    app.insert_identity("github", setup.owner, "9001").await;

    // when
    let read = setup.read().await;

    // then
    assert!(read.is_ok(), "{read:?}");
    assert_eq!(setup.grants().await, [grant(GITHUB_PERSON, false)]);
    assert_eq!(link(&setup).await.0, "active");
}

/// A failure of GitHub at the end of the wait does not stop the link. The next search decides.
#[sqlx::test(migrations = false)]
async fn a_failure_of_github_at_the_end_of_the_wait_keeps_the_link(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    app.set_access_wait(&setup.project, Some(-1)).await;
    app.insert_identity("github", setup.owner, "9001").await;
    let fake = &setup.fake;
    fake.refuse_github_permission("octo/app", GITHUB_PERSON.1, 502);

    // when
    let failed = setup.read().await;
    let kept = link(&setup).await;
    fake.replace_github_permission("octo/app", GITHUB_PERSON, "none");
    app.set_access_wait(&setup.project, Some(-1)).await;
    let refused = setup.read().await;

    // then
    assert!(failed.is_ok(), "{failed:?}");
    assert_eq!(kept.0, "active");
    assert_reason(refused, "REPOSITORY_NOT_VISIBLE");
    assert_eq!(link(&setup).await.0, "needs_attention");
}

/// An administrator who connects the account during the wait gives a grant to the repository.
#[sqlx::test(migrations = false)]
async fn an_administrator_ends_the_wait(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    app.set_access_wait(&setup.project, Some(-1)).await;
    let fake = &setup.fake;
    fake.answer_github_install(42, "octo", permissions(), &[(7, "octo/app", true)]);

    // when
    let workspace = app.workspace_of(setup.owner).await.to_string();
    let made = app.install_github(setup.owner, &workspace, 42).await;
    let read = setup.read().await;

    // then
    assert!(made.is_ok(), "{made:?}");
    assert!(read.is_ok(), "{read:?}");
    assert_eq!(setup.grants().await, [grant(GITHUB_PERSON, false)]);
}

/// The notice tells the first day to come. The end of a wait that passed, on a link that stopped,
/// does not count.
#[sqlx::test(migrations = false)]
async fn the_notice_tells_a_day_to_come(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    let mut days = Vec::new();
    for (repository, full_name) in [("8", "octo/web"), ("9", "octo/docs")] {
        let other = app.create_project(setup.owner, full_name).await.unwrap();
        let other = text(&other.id).to_owned();
        let link = LinkRow {
            project: &other,
            connection: &setup.connection,
            external_id: repository,
            full_name,
            default_branch: "main",
        };
        app.insert_repository_link(&link).await;
        days.push(other);
    }
    app.set_access_wait(&days[0], Some(-5)).await;
    app.set_access_wait(&days[1], Some(3)).await;
    sqlx::query(
        "UPDATE repository_links
         SET state = 'needs_attention', state_reason = 'REPOSITORY_NOT_VISIBLE'
         WHERE external_id IN ('8', '9')",
    )
    .execute(&app.pool)
    .await
    .unwrap();

    // when
    let read = setup.read().await;

    // then
    assert!(read.is_ok(), "{read:?}");
    let rows = notices(app.inbox(setup.owner).await);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].params["due_at"], in_14_days(app).await);
}
