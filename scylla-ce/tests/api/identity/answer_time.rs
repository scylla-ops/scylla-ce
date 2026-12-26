//! The tests of the time of the answers that must not tell if an account exists: a refused sign-in
//! and a sign-up. A wrong password counts when the client closes the request.

use std::time::{Duration, Instant};

use scylla_core::SignUpMode;
use scylla_testkit::TestApp;
use sqlx::PgPool;
use tonic::Code;

use crate::app;
use crate::identity::accounts::{app_in, PASSWORD};

/// The least time of an answer after the hash of a password.
pub(super) const LEAST: Duration = Duration::from_millis(100);

/// A password that no account of these tests has.
const WRONG: &str = "not the password of an account";

/// Adds an active account, and a lock or a state if `change` gives one.
pub(super) async fn account(app: &TestApp, email: &str, change: Option<&str>) {
    let user = app.user_with(email, Some(PASSWORD)).await;
    if let Some(change) = change {
        let change = format!("UPDATE {change} = $1");
        sqlx::query(sqlx::AssertSqlSafe(change))
            .bind(user.to_db())
            .execute(&app.pool)
            .await
            .unwrap();
    }
}

/// Each refused sign-in waits for the least time: an identifier that is not valid, an unknown one,
/// a wrong password, a locked account, a waiting one and a disabled one.
#[sqlx::test(migrations = false)]
async fn sign_in_refuses_each_account_after_the_least_time(pool: PgPool) {
    // given
    let app = app(pool).await;
    let lock = "passwords SET locked_until = now() + interval '1 hour' WHERE user_id";
    account(&app, "active@example.com", None).await;
    account(&app, "locked@example.com", Some(lock)).await;
    for status in ["pending", "disabled"] {
        let change = format!("users SET status = '{status}' WHERE id");
        account(&app, &format!("{status}@example.com"), Some(&change)).await;
    }

    // when
    let mut answers = Vec::new();
    for (identifier, password) in [
        ("not an identifier", PASSWORD),
        ("unknown@example.com", PASSWORD),
        ("active@example.com", WRONG),
        ("locked@example.com", PASSWORD),
        ("pending@example.com", PASSWORD),
        ("disabled@example.com", PASSWORD),
    ] {
        let start = Instant::now();
        let refused = app.sign_in(identifier, password).await.unwrap_err();
        answers.push((identifier, refused.code(), start.elapsed()));
    }

    // then
    for (identifier, code, time) in answers {
        assert_eq!(code, Code::Unauthenticated, "{identifier}");
        assert!(time >= LEAST, "{identifier}: {time:?}");
    }
}

/// A sign-up waits for the least time with a new email, with the email of an active account, and
/// with the email of a waiting one.
#[sqlx::test(migrations = false)]
async fn sign_up_answers_each_email_after_the_least_time(pool: PgPool) {
    // given
    let app = app_in(pool, SignUpMode::Open).await;
    let (new, active) = ("new@example.com", "active@example.com");
    account(&app, active, None).await;

    // when
    let mut times = Vec::new();
    for email in [new, active, new] {
        let start = Instant::now();
        app.sign_up(email, WRONG, "").await.unwrap();
        times.push((email, start.elapsed()));
    }

    // then
    for (email, time) in times {
        assert!(time >= LEAST, "{email}: {time:?}");
    }
}

/// Returns the count of the failures of the one password.
pub(super) async fn failures(app: &TestApp) -> i32 {
    sqlx::query_scalar("SELECT failed_attempts FROM passwords")
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

/// Waits until a statement of the test database waits for a lock.
pub(super) async fn wait_for_a_lock(app: &TestApp) {
    for _ in 0..500 {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&app.pool)
        .await
        .unwrap();
        if waiting > 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no statement waits for a lock");
}

/// A wrong password counts for the lockout, also when the client closes the request before the
/// answer.
#[sqlx::test(migrations = false)]
async fn sign_in_counts_a_failure_of_a_closed_request(pool: PgPool) {
    // given
    let app = app(pool).await;
    account(&app, "active@example.com", None).await;
    let mut row = app.pool.begin().await.unwrap();
    sqlx::query("SELECT user_id FROM passwords FOR UPDATE")
        .execute(&mut *row)
        .await
        .unwrap();

    // when
    tokio::select! {
        answer = app.sign_in("active@example.com", WRONG) => panic!("an answer: {answer:?}"),
        () = wait_for_a_lock(&app) => {}
    }
    tokio::time::sleep(LEAST).await;
    row.commit().await.unwrap();
    let mut counted = 0;
    for _ in 0..500 {
        counted = failures(&app).await;
        if counted > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // then
    assert_eq!(counted, 1);
}
