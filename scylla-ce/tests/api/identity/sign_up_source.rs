//! The tests of the origin of a sign-up: a new account keeps the name of the link of the public
//! site that brought the person, a bad name never stops a sign-up, and an origin never changes.

use scylla_core::SignUpMode;
use sqlx::PgPool;

use crate::app;
use crate::identity::accounts::{app_in, PASSWORD};

/// An origin of the tests.
pub(super) const SOURCE: &str = "home-hero";

/// Another origin of the tests.
const OTHER: &str = "pricing";

/// Returns the state and the origin of the account of an email. The account must exist.
pub(super) async fn account(pool: &PgPool, email: &str) -> (String, Option<String>) {
    sqlx::query_as(
        "SELECT u.status, u.sign_up_source
         FROM users u JOIN user_emails e ON e.user_id = u.id
         WHERE e.email = $1",
    )
    .bind(email)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Makes the answer of `account` for the tests.
pub(super) fn has(status: &str, source: Option<&str>) -> (String, Option<String>) {
    (status.to_owned(), source.map(str::to_owned))
}

/// A sign-up with a password keeps its origin, and the link of the mail does not change it.
#[sqlx::test(migrations = false)]
async fn sign_up_keeps_the_origin(pool: PgPool) {
    // given
    let app = app_in(pool.clone(), SignUpMode::Open).await;
    let email = "new@example.com";

    // when
    app.sign_up_from(email, PASSWORD, "", Some(SOURCE))
        .await
        .unwrap();
    let before = account(&pool, email).await;
    let token = app.mails.token(email, "verify-email").await;
    app.verify_email(&token).await.unwrap();

    // then
    assert_eq!(before, has("pending", Some(SOURCE)));
    assert_eq!(account(&pool, email).await, has("active", Some(SOURCE)));
    assert!(app.sign_in(email, PASSWORD).await.is_ok());
}

/// A sign-up with no origin or with a bad origin makes the account, and stores nothing. The
/// longest name has 64 characters.
#[sqlx::test(migrations = false)]
async fn sign_up_ignores_a_bad_origin(pool: PgPool) {
    // given
    let app = app_in(pool.clone(), SignUpMode::Open).await;
    let (longest, too_long) = ("a".repeat(64), "a".repeat(65));
    let cases = [
        (None, None),
        (Some(""), None),
        (Some("<script>x"), None),
        (Some("Home-Hero"), None),
        (Some(too_long.as_str()), None),
        (Some(longest.as_str()), Some(longest.as_str())),
    ];

    for (number, (sent, stored)) in cases.into_iter().enumerate() {
        // when
        let email = format!("person{number}@example.com");
        let result = app.sign_up_from(&email, PASSWORD, "", sent).await;

        // then
        assert!(result.is_ok(), "{sent:?}: {result:?}");
        let found = account(&pool, &email).await;
        assert_eq!(found, has("pending", stored), "{sent:?}");
    }
}

/// A second sign-up with the email of an account gets the same answer and never changes the origin
/// of the account: a pending or a verified account, with an origin or with none.
#[sqlx::test(migrations = false)]
async fn a_second_sign_up_never_changes_the_origin(pool: PgPool) {
    // given
    let app = app_in(pool.clone(), SignUpMode::Open).await;
    let cases = [
        ("pending@example.com", Some(SOURCE), false),
        ("pending-none@example.com", None, false),
        ("active@example.com", Some(SOURCE), true),
        ("active-none@example.com", None, true),
    ];

    for (email, first, verified) in cases {
        // given
        app.sign_up_from(email, PASSWORD, "", first).await.unwrap();
        if verified {
            let token = app.mails.token(email, "verify-email").await;
            app.verify_email(&token).await.unwrap();
        }

        // when
        let second = app.sign_up_from(email, PASSWORD, "", Some(OTHER)).await;

        // then
        assert!(second.is_ok(), "{email}: {second:?}");
        let status = if verified { "active" } else { "pending" };
        assert_eq!(account(&pool, email).await, has(status, first), "{email}");
    }
}

/// A person with an invitation gets the origin of the request, if there is one.
#[sqlx::test(migrations = false)]
async fn sign_up_with_an_invitation_keeps_the_origin(pool: PgPool) {
    // given
    let app = app(pool.clone()).await;
    let owner = app.user().await;
    let workspace = app.workspace_of(owner).await;

    for (email, source) in [
        ("with@example.com", Some(SOURCE)),
        ("none@example.com", None),
    ] {
        // given
        app.create_invitation(owner, workspace, email, "member")
            .await
            .unwrap();
        let token = app.mails.token(email, "accept-invitation").await;

        // when
        app.sign_up_from(email, PASSWORD, &token, source)
            .await
            .unwrap();

        // then
        assert_eq!(account(&pool, email).await, has("active", source));
    }
}
