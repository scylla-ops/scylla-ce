//! The tests of the personal workspace of a user: it comes with the first proof of the email, one
//! time only, and a sign-up leaves each slug free until then.

use scylla_core::SignUpMode;
use scylla_domain::identity::actors::ActorId;
use scylla_domain::tenancy::workspaces::WorkspaceId;
use scylla_proto::accounts::v1::UpdateUserRequest;
use scylla_proto::workspaces::v1::Workspace;
use scylla_testkit::{id, text, TestApp};
use sqlx::PgPool;
use tonic::{Code, Status};

use crate::app;
use crate::identity::accounts::{app_in, PASSWORD};
use crate::identity::mails::end_cooldown;

/// The email of the sign-ups.
pub(super) const EMAIL: &str = "new@example.com";

/// Starts a server with an open sign-up, signs up `EMAIL`, and returns the user that waits for the
/// check of its email.
pub(super) async fn waiting(pool: PgPool) -> (TestApp, ActorId) {
    let app = app_in(pool, SignUpMode::Open).await;
    app.sign_up(EMAIL, PASSWORD, "").await.unwrap();
    let user =
        sqlx::query_scalar("SELECT user_id FROM user_emails WHERE email = 'new@example.com'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    (app, ActorId::from_db(user))
}

/// Opens the last link to `EMAIL` that verifies it.
async fn verify(app: &TestApp) {
    let token = app.mails.token(EMAIL, "verify-email").await;
    app.verify_email(&token).await.unwrap();
}

/// Returns the name and the slug of each workspace that a user owns, oldest first.
pub(super) async fn owned(app: &TestApp, user: ActorId) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT w.name, w.slug FROM workspaces w
         JOIN workspace_owners o ON o.workspace_id = w.id
         WHERE o.user_id = $1 ORDER BY w.id",
    )
    .bind(user.to_db())
    .fetch_all(&app.pool)
    .await
    .unwrap()
}

/// Makes the list of `owned` for one personal workspace.
fn personal(slug: &str) -> Vec<(String, String)> {
    vec![("Personal".to_owned(), slug.to_owned())]
}

/// Asks for the slug `new-user` with a chosen slug, with a name and with a change of a workspace. The
/// slug is free again after each answer.
async fn ask_for_the_slug(app: &TestApp, user: ActorId) -> [Result<String, Code>; 3] {
    let slug = Some("new-user");
    let other = app.create_workspace(user, "Other").await.unwrap();
    let chosen = app.create_workspace_with(user, "Any", slug).await;
    let chosen = free(app, user, chosen).await;
    let derived = app.create_workspace(user, "New User").await;
    let derived = free(app, user, derived).await;
    let changed = app
        .update_workspace(user, text(&other.id), None, slug)
        .await;
    [chosen, derived, free(app, user, changed).await]
}

/// Moves each workspace of a user to a slug of its id, and returns the slug of an answer.
async fn free(
    app: &TestApp,
    user: ActorId,
    answer: Result<Workspace, Status>,
) -> Result<String, Code> {
    sqlx::query(
        "UPDATE workspaces SET slug = right(id::text, 12)
         WHERE id IN (SELECT workspace_id FROM workspace_owners WHERE user_id = $1)",
    )
    .bind(user.to_db())
    .execute(&app.pool)
    .await
    .unwrap();
    answer
        .map(|workspace| workspace.slug)
        .map_err(|status| status.code())
}

/// A sign-up takes no slug, for a known and for an unknown email.
#[sqlx::test(migrations = false)]
async fn sign_up_leaves_the_same_slugs_free_for_each_email(pool: PgPool) {
    // given
    let app = app_in(pool, SignUpMode::Open).await;
    let known = "known@example.com";
    app.user_with(known, Some(PASSWORD)).await;
    let other = app.user().await;

    // when
    app.sign_up(known, PASSWORD, "").await.unwrap();
    let after_known = ask_for_the_slug(&app, other).await;
    app.sign_up(EMAIL, PASSWORD, "").await.unwrap();
    let after_unknown = ask_for_the_slug(&app, other).await;

    // then
    assert_eq!(after_known, [(); 3].map(|()| Ok("new-user".to_owned())));
    assert_eq!(after_unknown, after_known);
}

/// The check of the email gives one personal workspace, with the slug of the name. The user owns
/// it alone, and it does not count for the limit of the workspaces.
#[sqlx::test(migrations = false)]
async fn verify_email_gives_the_personal_workspace(pool: PgPool) {
    // given
    let (app, user) = waiting(pool).await;
    let before = owned(&app, user).await;

    // when
    verify(&app).await;
    let after = owned(&app, user).await;
    let workspace = app.workspace_of(user).await;
    let another = app.create_workspace_as_is(user, "Team", None).await;

    // then
    assert!(before.is_empty(), "{before:?}");
    assert_eq!(after, personal("new-user"));
    assert_eq!(app.owner_count(workspace).await, 1);
    assert!(another.is_ok(), "{another:?}");
}

/// A slug that another workspace took before the check gets a suffix.
#[sqlx::test(migrations = false)]
async fn verify_email_gives_a_free_slug(pool: PgPool) {
    // given
    let (app, user) = waiting(pool).await;
    let other = app.user().await;
    app.create_workspace_with(other, "Any", Some("new-user"))
        .await
        .unwrap();

    // when
    verify(&app).await;

    // then
    assert_eq!(owned(&app, user).await, personal("new-user-2"));
}

/// The link of a reset proves the email too, so it gives the personal workspace.
#[sqlx::test(migrations = false)]
async fn reset_password_gives_the_personal_workspace(pool: PgPool) {
    // given
    let (app, user) = waiting(pool).await;
    app.request_reset(EMAIL).await.unwrap();
    app.mails.wait(EMAIL, 2).await;
    let token = app.mails.token(EMAIL, "reset-password").await;

    // when
    app.reset_password(&token, PASSWORD).await.unwrap();

    // then
    assert_eq!(owned(&app, user).await, personal("new-user"));
    assert!(app.sign_in(EMAIL, PASSWORD).await.is_ok());
}

/// Two valid links at the same time give one workspace.
#[sqlx::test(migrations = false)]
async fn verify_email_with_two_links_gives_one_workspace(pool: PgPool) {
    // given
    let (app, user) = waiting(pool).await;
    let first = app.mails.token(EMAIL, "verify-email").await;
    end_cooldown(&app, user).await;
    app.sign_up(EMAIL, PASSWORD, "").await.unwrap();
    let second = app.mails.token(EMAIL, "verify-email").await;

    // when
    let (one, two) = tokio::join!(app.verify_email(&first), app.verify_email(&second));

    // then
    assert_ne!(first, second);
    assert!(one.is_ok() && two.is_ok(), "{one:?} {two:?}");
    assert_eq!(owned(&app, user).await, personal("new-user"));
}

/// An admin that activates a waiting account gives it its workspace. A later check adds none.
#[sqlx::test(migrations = false)]
async fn set_user_status_gives_the_personal_workspace(pool: PgPool) {
    // given
    let (app, user) = waiting(pool).await;
    let admin = app.admin().await;

    // when
    app.set_user_status(admin, &user.to_string(), "active")
        .await
        .unwrap();
    let active = owned(&app, user).await;
    verify(&app).await;

    // then
    assert_eq!(active, personal("new-user"));
    assert_eq!(owned(&app, user).await, active);
}

/// An admin that sets the email of a waiting account gives it its workspace, with the slug of the
/// handle. A later activation adds none.
#[sqlx::test(migrations = false)]
async fn update_user_with_an_email_gives_the_personal_workspace(pool: PgPool) {
    // given
    let (app, user) = waiting(pool).await;
    let admin = app.admin().await;
    let request = |email: Option<&str>| UpdateUserRequest {
        user_id: Some(id(user.to_string())),
        display_name: None,
        handle: Some("nina".to_owned()),
        email: email.map(str::to_owned),
    };

    // when
    app.update_user(admin, request(None)).await.unwrap();
    let with_a_handle = owned(&app, user).await;
    app.update_user(admin, request(Some("nina@example.com")))
        .await
        .unwrap();
    let with_an_email = owned(&app, user).await;
    app.set_user_status(admin, &user.to_string(), "active")
        .await
        .unwrap();

    // then
    assert!(with_a_handle.is_empty(), "{with_a_handle:?}");
    assert_eq!(with_an_email, personal("nina"));
    assert_eq!(owned(&app, user).await, with_an_email);
}

/// An account that an admin disables before the check gets one workspace at the check, and none at
/// the activation.
#[sqlx::test(migrations = false)]
async fn a_disabled_account_gets_one_workspace_at_its_check(pool: PgPool) {
    // given
    let (app, user) = waiting(pool).await;
    let admin = app.admin().await;
    let target = user.to_string();

    // when
    app.set_user_status(admin, &target, "disabled")
        .await
        .unwrap();
    verify(&app).await;
    app.set_user_status(admin, &target, "active").await.unwrap();

    // then
    assert_eq!(owned(&app, user).await, personal("new-user"));
}

/// An active user that deleted its workspace gets no new one from a change of its state.
#[sqlx::test(migrations = false)]
async fn set_user_status_gives_no_second_workspace(pool: PgPool) {
    // given
    let app = app(pool).await;
    let (admin, user) = (app.admin().await, app.user().await);
    let workspace = app.workspace_of(user).await.to_string();
    app.delete_workspace(user, &workspace).await.unwrap();

    // when
    for status in ["disabled", "active"] {
        app.set_user_status(admin, &user.to_string(), status)
            .await
            .unwrap();
    }

    // then
    assert!(owned(&app, user).await.is_empty());
}

/// An account of version 0.8.5 waits for its check with its workspace: it keeps this one.
#[sqlx::test(migrations = false)]
async fn verify_email_keeps_the_workspace_of_an_older_account(pool: PgPool) {
    // given
    let (app, user) = waiting(pool).await;
    sqlx::query(
        "WITH made AS (INSERT INTO workspaces (id, name, slug) VALUES ($1, 'Personal', 'older')
                       RETURNING id)
         INSERT INTO workspace_owners (workspace_id, user_id) SELECT id, $2 FROM made",
    )
    .bind(WorkspaceId::generate().to_db())
    .bind(user.to_db())
    .execute(&app.pool)
    .await
    .unwrap();

    // when
    verify(&app).await;

    // then
    assert_eq!(owned(&app, user).await, personal("older"));
}
