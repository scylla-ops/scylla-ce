//! The tests of the lockout with attempts that come at the same time: a right password that finds a
//! lock after its check, and several good sign-ins.

use std::time::{Duration, Instant};

use scylla_testkit::TestApp;
use sqlx::PgPool;
use tonic::Code;

use super::answer_time::{account, failures, wait_for_a_lock, LEAST};
use crate::app;
use crate::identity::accounts::PASSWORD;
use crate::identity::mails::SETTLE;

/// The email of the one account of a test.
const EMAIL: &str = "ada@example.com";

/// Signs in with the right password, and locks the account during the check of the password.
/// Returns the code of the refusal and the time of the answer after the lock.
async fn sign_in_during_a_lock(app: &TestApp) -> (Code, Duration) {
    // Hold the row of the password, as a failure does.
    let mut failure = app.pool.begin().await.unwrap();
    sqlx::query("SELECT user_id FROM passwords FOR UPDATE")
        .execute(&mut *failure)
        .await
        .unwrap();

    // Lock the account when the sign-in waits for this row.
    let start = Instant::now();
    let (answer, ()) = tokio::join!(app.sign_in(EMAIL, PASSWORD), async {
        wait_for_a_lock(app).await;
        sqlx::query(
            "UPDATE passwords
             SET failed_attempts = 5, locked_until = now() + interval '1 minute'",
        )
        .execute(&mut *failure)
        .await
        .unwrap();
        failure.commit().await.unwrap();
    });
    (
        answer.expect_err("the account has a lock").code(),
        start.elapsed(),
    )
}

/// A right password opens no session when other attempts lock the account during its check. The
/// refusal has the least time, and the lock stays.
#[sqlx::test(migrations = false)]
async fn sign_in_refuses_the_right_password_after_a_lock_during_its_check(pool: PgPool) {
    // given
    let app = app(pool).await;
    account(&app, EMAIL, None).await;

    // when
    let (code, time) = sign_in_during_a_lock(&app).await;
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let after = app.sign_in(EMAIL, PASSWORD).await.unwrap_err().code();

    // then
    assert_eq!(
        (code, after),
        (Code::Unauthenticated, Code::Unauthenticated)
    );
    assert!(time >= LEAST, "{time:?}");
    assert_eq!((sessions, failures(&app).await), (0, 5));
}

/// A waiting account that gets a lock during the check of its right password sends no link.
#[sqlx::test(migrations = false)]
async fn sign_in_sends_no_link_after_a_lock_during_its_check(pool: PgPool) {
    // given
    let app = app(pool).await;
    account(&app, EMAIL, Some("users SET status = 'pending' WHERE id")).await;

    // when
    let (code, _) = sign_in_during_a_lock(&app).await;
    tokio::time::sleep(SETTLE).await;

    // then
    assert_eq!(code, Code::Unauthenticated);
    assert!(app.mails.to(EMAIL).await.is_empty());
}

/// Several good sign-ins of one account at the same time each open a session, and count no failure.
#[sqlx::test(migrations = false)]
async fn sign_in_opens_a_session_for_each_good_attempt(pool: PgPool) {
    // given
    let app = app(pool).await;
    account(&app, EMAIL, None).await;

    // when
    let attempt = || app.sign_in(EMAIL, PASSWORD);
    let answers = tokio::join!(
        attempt(),
        attempt(),
        attempt(),
        attempt(),
        attempt(),
        attempt()
    );

    // then
    let (first, second, third, fourth, fifth, sixth) = answers;
    for answer in [first, second, third, fourth, fifth, sixth] {
        assert!(answer.is_ok(), "{answer:?}");
    }
    assert_eq!(failures(&app).await, 0);
}
