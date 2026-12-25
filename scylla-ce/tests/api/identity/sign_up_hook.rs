//! The tests of the hook after a sign-up: it gets the new user and the cookies of the request, only
//! for an account that a person makes, and it never stops the sign-up.

use std::sync::{Arc, Mutex};

use scylla_core::api::ServeOptions;
use scylla_core::SignUpMode;
use scylla_domain::identity::actors::ActorId;
use scylla_extension::{async_trait, AfterSignUp, HookError, Rejection, SignUpContext, Tx};
use scylla_testkit::{Logs, TestApp};
use sqlx::PgPool;

use crate::identity::accounts::PASSWORD;
use crate::identity::browser::Browser;
use crate::identity::idp::{Idp, CLIENT_ID};
use crate::identity::sign_in_link::{APP_URL, EMAIL};

/// The cookie of the tests.
const COOKIE: &str = "visit";

/// The value of the cookie of the tests.
const VALUE: &str = "secret-visit";

/// The email of a sign-up with a password.
const NEW: &str = "new@example.com";

/// The calls of the `Record` hook: the user and the cookie of each one.
type Calls = Arc<Mutex<Vec<(ActorId, Option<String>)>>>;

/// A hook that records each call.
struct Record(Calls);

#[async_trait]
impl AfterSignUp for Record {
    async fn after_sign_up(&self, _tx: &mut Tx<'_>, ctx: &SignUpContext) -> Result<(), HookError> {
        let cookie = ctx.cookie(COOKIE).map(str::to_owned);
        self.0.lock().unwrap().push((ctx.user, cookie));
        Ok(())
    }
}

/// A hook that disables the new user, then fails on the database with the cookie in its statement.
struct Fail;

#[async_trait]
impl AfterSignUp for Fail {
    async fn after_sign_up(&self, tx: &mut Tx<'_>, ctx: &SignUpContext) -> Result<(), HookError> {
        disable(tx, ctx.user).await?;
        sqlx::query("SELECT $1::uuid")
            .bind(ctx.cookie(COOKIE))
            .execute(&mut **tx)
            .await?;
        Ok(())
    }
}

/// A hook that disables the new user, then refuses.
struct Refuse;

#[async_trait]
impl AfterSignUp for Refuse {
    async fn after_sign_up(&self, tx: &mut Tx<'_>, ctx: &SignUpContext) -> Result<(), HookError> {
        disable(tx, ctx.user).await?;
        Err(Rejection::new("TEST_REFUSED", VALUE).into())
    }
}

/// Changes the state of a user, to see that the savepoint takes the change back.
async fn disable(tx: &mut Tx<'_>, user: ActorId) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE users SET status = 'disabled' WHERE id = $1")
        .bind(user.to_db())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Starts a server with these hooks, then a `Record` hook, and the provider `idp`.
async fn app_with(pool: PgPool, hooks: Vec<Arc<dyn AfterSignUp>>) -> (TestApp, Calls, Idp) {
    let calls = Calls::default();
    let edition = hooks
        .into_iter()
        .fold(scylla_core::edition("test"), |edition, hook| {
            edition.after_sign_up(hook)
        })
        .after_sign_up(Arc::new(Record(Arc::clone(&calls))))
        .build();
    let mut options = ServeOptions::default();
    options.accounts.sign_up_mode = SignUpMode::Open;
    let app = TestApp::spawn_with(pool, edition, options).await;
    let idp = Idp::start().await;
    app.add_oidc_provider("idp", idp.url(), CLIENT_ID, None, true)
        .await;
    (app, calls, idp)
}

/// Makes a browser with the cookie of the tests.
fn browser() -> Browser {
    let mut browser = Browser::new();
    browser.cookies.insert(COOKIE.to_owned(), VALUE.to_owned());
    browser
}

/// Signs up with a password and the cookie of the tests.
async fn sign_up(app: &TestApp, email: &str) {
    let headers = [("cookie", "visit=secret-visit; other=1")];
    app.sign_up_with_headers(email, PASSWORD, &headers)
        .await
        .unwrap();
}

/// Returns the id of the user of an email.
async fn user(pool: &PgPool, email: &str) -> ActorId {
    let id = sqlx::query_scalar("SELECT user_id FROM user_emails WHERE email = $1")
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap();
    ActorId::from_db(id)
}

/// A sign-up with a password gives the new user and its cookie. A second sign-up with the same email
/// and an account of an operator call no hook.
#[sqlx::test(migrations = false)]
async fn a_password_sign_up_calls_the_hook_one_time(pool: PgPool) {
    // given
    let (app, calls, _idp) = app_with(pool.clone(), Vec::new()).await;

    // when
    sign_up(&app, NEW).await;
    sign_up(&app, NEW).await;
    app.user_with("operator@example.com", Some(PASSWORD)).await;

    // then
    let expected = (user(&pool, NEW).await, Some(VALUE.to_owned()));
    assert_eq!(*calls.lock().unwrap(), [expected]);
}

/// A sign-up with a provider gives the cookie of the callback. A later sign-in calls no hook.
#[sqlx::test(migrations = false)]
async fn a_provider_sign_up_calls_the_hook_one_time(pool: PgPool) {
    // given
    let (app, calls, _idp) = app_with(pool.clone(), Vec::new()).await;

    // when
    let first = browser().sign_in(&app, "idp", "").await;
    let second = browser().sign_in(&app, "idp", "").await;

    // then
    assert_eq!([&first.location, &second.location], [APP_URL, APP_URL]);
    let expected = (user(&pool, EMAIL).await, Some(VALUE.to_owned()));
    assert_eq!(*calls.lock().unwrap(), [expected]);
}

/// A provider with the email of an account, and a link to a signed-in user, make no account: they
/// call no hook.
#[sqlx::test(migrations = false)]
async fn a_link_of_a_provider_never_calls_the_hook(pool: PgPool) {
    // given
    let (app, calls, _idp) = app_with(pool.clone(), Vec::new()).await;
    app.user_with(EMAIL, Some(PASSWORD)).await;
    let session = app.sign_in(EMAIL, PASSWORD).await.unwrap();

    // when
    let waits = browser().sign_in(&app, "idp", "").await;
    let mut signed_in = browser();
    let cookie = ("scylla_session".to_owned(), session.refresh_token);
    signed_in.cookies.extend([cookie]);
    let linked = signed_in.sign_in(&app, "idp", "link=true").await;

    // then
    assert_eq!(waits.location, format!("{APP_URL}/sign-in-link"));
    assert_eq!(linked.location, APP_URL);
    assert!(calls.lock().unwrap().is_empty());
}

/// A hook with a failed statement and a hook that refuses keep the account and its mail, lose their
/// own writes, and let the next hook run. The log names no value of the request.
#[sqlx::test(migrations = false)]
async fn a_failed_hook_never_stops_a_sign_up(pool: PgPool) {
    // given
    let hooks: Vec<Arc<dyn AfterSignUp>> = vec![Arc::new(Fail), Arc::new(Refuse)];
    let (app, calls, _idp) = app_with(pool.clone(), hooks).await;
    let logs = Logs::json();
    logs.rearm();

    // when
    sign_up(&app, NEW).await;
    let step = browser().sign_in(&app, "idp", "").await;

    // then
    let token = app.mails.token(NEW, "verify-email").await;
    app.verify_email(&token).await.unwrap();
    assert!(app.sign_in(NEW, PASSWORD).await.is_ok());
    assert_eq!(step.location, APP_URL);
    let users = [user(&pool, NEW).await, user(&pool, EMAIL).await];
    let expected = users.map(|user| (user, Some(VALUE.to_owned())));
    assert_eq!(*calls.lock().unwrap(), expected);
    let text = logs.text();
    let warnings = text.matches("a hook after a sign-up failed").count();
    assert_eq!(warnings, 4, "{text}");
    assert!(text.contains("\"sqlstate\":\"42846\"") || text.contains("\"sqlstate\":\"22P02\""));
    assert!(!text.contains(VALUE), "{text}");
}
