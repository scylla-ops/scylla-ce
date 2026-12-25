//! The tests of a user that already had its first proof: it gets no other personal workspace, and
//! its password reset does not wait for the row of the user.

use std::time::Duration;

use sqlx::PgPool;

use crate::app;
use crate::identity::accounts::PASSWORD;
use crate::identity::personal_workspace::{owned, waiting, EMAIL};

/// An account that an admin activated, and that deleted its workspace, gets no new one from a
/// reset of its password.
#[sqlx::test(migrations = false)]
async fn reset_password_gives_an_active_account_no_second_workspace(pool: PgPool) {
    // given
    let (app, user) = waiting(pool).await;
    let admin = app.admin().await;
    app.set_user_status(admin, &user.to_string(), "active")
        .await
        .unwrap();
    let workspace = app.workspace_of(user).await.to_string();
    app.delete_workspace(user, &workspace).await.unwrap();
    app.request_reset(EMAIL).await.unwrap();
    app.mails.wait(EMAIL, 2).await;
    let token = app.mails.token(EMAIL, "reset-password").await;

    // when
    app.reset_password(&token, PASSWORD).await.unwrap();

    // then
    let workspaces = owned(&app, user).await;
    assert!(workspaces.is_empty(), "{workspaces:?}");
}

/// The reset of a verified account ends while another transaction holds the row of the user, as a
/// new reset link does.
#[sqlx::test(migrations = false)]
async fn reset_password_of_a_verified_account_takes_no_lock_of_the_user(pool: PgPool) {
    // given
    let app = app(pool).await;
    let user = app.user_with(EMAIL, Some(PASSWORD)).await;
    app.request_reset(EMAIL).await.unwrap();
    app.mails.wait(EMAIL, 1).await;
    let token = app.mails.token(EMAIL, "reset-password").await;
    let mut other = app.pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user.to_db())
        .execute(&mut *other)
        .await
        .unwrap();

    // when
    let reset = app.reset_password(&token, PASSWORD);
    let result = tokio::time::timeout(Duration::from_secs(10), reset).await;

    // then
    assert!(matches!(result, Ok(Ok(_))), "{result:?}");
}
