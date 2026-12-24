//! The tests of the origin of a sign-up: a new account keeps the name of the link of the public
//! site that brought the person, a bad name never stops a sign-up, and an origin never changes. The query of the
//! sign-ups counts the accounts of a period for each origin.

use scylla_core::SignUpMode;
use sqlx::{AssertSqlSafe, PgPool, Row};

use crate::app;
use crate::identity::accounts::{app_in, PASSWORD};

/// The query of the sign-ups by origin, for `psql`.
const QUERY: &str = include_str!("../../../../deploy/queries/sign-up-sources.sql");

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

/// The query counts the accounts of a period in UTC, with its start and without its end, for each
/// origin: all of them, and those with a verified email. A deleted account is not in the counts.
#[sqlx::test(migrations = false)]
async fn the_query_counts_the_sign_ups_by_origin(pool: PgPool) {
    // given
    let app = app(pool.clone()).await;
    let rows = [
        ("2027-01-01T00:00:00Z", Some(SOURCE), true),
        ("2027-01-31T23:59:59Z", Some(SOURCE), true),
        ("2027-01-15T12:00:00Z", Some(SOURCE), false),
        ("2027-01-15T12:00:00Z", Some(OTHER), true),
        ("2027-01-15T12:00:00Z", None, false),
        ("2026-12-31T23:59:59Z", Some(SOURCE), true),
        ("2027-02-01T00:00:00Z", Some(SOURCE), true),
    ];
    for (created, source, verified) in rows {
        let user = app.user().await;
        sqlx::query(
            "WITH email AS (
                 UPDATE user_emails SET verified_at = CASE WHEN $4 THEN now() END
                 WHERE user_id = $1
             )
             UPDATE users SET created_at = $2::text::timestamptz, sign_up_source = $3
             WHERE id = $1",
        )
        .bind(user.to_db())
        .bind(created)
        .bind(source)
        .bind(verified)
        .execute(&pool)
        .await
        .unwrap();
    }
    let email = "gone@example.com";
    app.user_with(email, Some(PASSWORD)).await;
    sqlx::query(
        "UPDATE users SET created_at = '2027-01-15T12:00:00Z', sign_up_source = $2
         WHERE id = (SELECT user_id FROM user_emails WHERE email = $1)",
    )
    .bind(email)
    .bind(SOURCE)
    .execute(&pool)
    .await
    .unwrap();
    let session = app.sign_in(email, PASSWORD).await.unwrap();
    app.delete_account(&session.token.unwrap().value, PASSWORD)
        .await
        .unwrap();

    // when
    let query = QUERY
        .replace(":'period_start'", "'2027-01-01'")
        .replace(":'period_end'", "'2027-02-01'");
    let counts: Vec<(String, i64, i64)> = sqlx::raw_sql(AssertSqlSafe(query))
        .fetch_all(&pool)
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();

    // then
    let expected = [
        ("(all)", 5, 3),
        (SOURCE, 3, 2),
        (OTHER, 1, 1),
        ("(not known)", 1, 0),
    ];
    assert_eq!(
        counts,
        expected.map(|(origin, created, verified)| (origin.to_owned(), created, verified))
    );
}
