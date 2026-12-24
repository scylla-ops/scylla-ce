//! The tests of the origin of a sign-up with an identity provider: the start gives it, only a new
//! account keeps it, and a bad value never stops a sign-in.

use scylla_testkit::TestApp;
use sqlx::PgPool;

use crate::app;
use crate::identity::accounts::PASSWORD;
use crate::identity::browser::Browser;
use crate::identity::idp::{person, Idp, CLIENT_ID};
use crate::identity::sign_in_link::{app_with_idp, identities, link, APP_URL, EMAIL};
use crate::identity::sign_up_source::{account, has, SOURCE};

/// Signs in at the provider `idp` with a query in a new browser. The sign-in must end in the web
/// app with a session.
async fn sign_in(app: &TestApp, query: &str) {
    let mut browser = Browser::new();
    let step = browser.sign_in(app, "idp", query).await;
    assert_eq!((step.status, step.location.as_str()), (303, APP_URL));
    assert!(browser.cookies.contains_key("scylla_session"), "{query}");
}

/// A new account of a provider keeps the origin of the start. A later sign-in with another origin
/// does not change it.
#[sqlx::test(migrations = false)]
async fn a_provider_sign_up_keeps_the_origin(pool: PgPool) {
    // given
    let (app, _idp) = app_with_idp(pool.clone()).await;

    // when
    sign_in(&app, "from=home-hero").await;
    let first = account(&pool, EMAIL).await;
    sign_in(&app, "from=pricing").await;

    // then
    assert_eq!(first, has("active", Some(SOURCE)));
    assert_eq!(account(&pool, EMAIL).await, first);
}

/// A start with no origin, a bad origin or two origins makes the account, and stores nothing. The
/// longest name has 64 characters.
#[sqlx::test(migrations = false)]
async fn a_provider_sign_up_ignores_a_bad_origin(pool: PgPool) {
    // given
    let (app, idp) = app_with_idp(pool.clone()).await;
    let (longest, too_long) = ("a".repeat(64), "a".repeat(65));
    let cases = [
        (String::new(), None),
        ("from=".to_owned(), None),
        ("from=%3Cscript%3Ex".to_owned(), None),
        ("from=Home-Hero".to_owned(), None),
        ("from=a&from=b".to_owned(), None),
        (format!("from={too_long}"), None),
        (format!("from={longest}"), Some(longest.as_str())),
    ];

    for (number, (query, stored)) in cases.into_iter().enumerate() {
        // given
        let email = format!("person{number}@idp.example");
        idp.sign_in_as(person(&format!("person{number}"), &email, true));

        // when
        sign_in(&app, &query).await;

        // then
        let found = account(&pool, &email).await;
        assert_eq!(found, has("active", stored), "{query}");
    }
}

/// A provider that a signed-in user links never changes the origin of its account, and the flow of
/// the link keeps no origin.
#[sqlx::test(migrations = false)]
async fn a_link_of_a_provider_never_changes_the_origin(pool: PgPool) {
    // given
    let (app, _idp) = app_with_idp(pool.clone()).await;
    let email = "ada@example.com";
    app.user_with(email, Some(PASSWORD)).await;
    let session = app.sign_in(email, PASSWORD).await.unwrap();
    let mut browser = Browser::new();
    let cookie = ("scylla_session".to_owned(), session.refresh_token);
    browser.cookies.extend([cookie]);

    // when
    let start = format!("http://{}/auth/idp/start?link=true&from=other", app.addr);
    let start = browser.get(&start).await;
    let flow: Option<String> = sqlx::query_scalar("SELECT sign_up_source FROM sign_in_flows")
        .fetch_one(&pool)
        .await
        .unwrap();
    let provider = browser.get(&start.location).await;
    let end = browser.get(&provider.location).await;

    // then
    assert_eq!(flow, None);
    assert_eq!((end.status, end.location.as_str()), (303, APP_URL));
    assert_eq!(identities(&pool).await, 1);
    assert_eq!(account(&pool, email).await, has("active", None));
}

/// A provider with the email of an account waits for the password, and the link does not change the
/// origin of the account.
#[sqlx::test(migrations = false)]
async fn a_known_email_of_a_provider_never_changes_the_origin(pool: PgPool) {
    // given
    let (app, _idp) = app_with_idp(pool.clone()).await;
    app.sign_up_from(EMAIL, PASSWORD, "", Some(SOURCE))
        .await
        .unwrap();
    let token = app.mails.token(EMAIL, "verify-email").await;
    app.verify_email(&token).await.unwrap();

    // when
    let mut browser = Browser::new();
    let waits = browser.sign_in(&app, "idp", "from=pricing").await;
    let before = account(&pool, EMAIL).await;
    link(&app, &browser, PASSWORD).await.unwrap();

    // then
    assert_eq!(waits.location, format!("{APP_URL}/sign-in-link"));
    assert_eq!(before, has("active", Some(SOURCE)));
    assert_eq!(account(&pool, EMAIL).await, before);
}

/// In the mode `invite_only`, a person that comes with a provider and an invitation keeps the
/// origin of the start.
#[sqlx::test(migrations = false)]
async fn an_invited_person_of_a_provider_keeps_the_origin(pool: PgPool) {
    // given
    let app = app(pool.clone()).await;
    let idp = Idp::start().await;
    app.add_oidc_provider("idp", idp.url(), CLIENT_ID, None, true)
        .await;
    let owner = app.user().await;
    let workspace = app.workspace_of(owner).await;
    app.create_invitation(owner, workspace, EMAIL, "member")
        .await
        .unwrap();

    // when
    sign_in(&app, "from=home-hero").await;

    // then
    assert_eq!(account(&pool, EMAIL).await, has("active", Some(SOURCE)));
}
