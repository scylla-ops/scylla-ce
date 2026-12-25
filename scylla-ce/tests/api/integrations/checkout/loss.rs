//! The tests of the repair of a link after the end of an access at a checkout: the account comes
//! back in the choice, and a person with access connects it again.

use std::time::Duration;

use scylla_proto::integrations::v1::CompleteGitHubInstallRequest;
use scylla_testkit::GITHUB_PERSON;
use serde_json::json;
use sqlx::PgPool;

use super::scope::{active, setup, stopped, Setup, PERMISSION};

/// Another person, who administers the organization.
const OWNER: (i64, &str) = (9002, "octo-owner");

/// Programs a fake GitHub where `OWNER` administers the organization `octo`, and where
/// `GITHUB_PERSON` has a level on `octo/app`.
fn answer_owner(setup: &Setup, level: &str) {
    let fake = &setup.fake;
    let permissions = json!({
        "checks": "write", "contents": "read", "pull_requests": "read", "metadata": "read",
    });
    fake.answer_github_install(42, "octo", permissions, &[(7, "octo/app", true)]);
    fake.replace_github_person(OWNER);
    fake.replace_github_permission("octo/app", OWNER, "admin");
    fake.replace_github_permission("octo/app", GITHUB_PERSON, level);
}

/// Opens the choice of an account as `OWNER`. Connects the first account, and returns the ids of
/// the installations of the choice.
async fn choose_and_connect(setup: &Setup) -> Vec<String> {
    // Open the choice.
    let (app, owner) = (&setup.app, setup.linked.owner);
    let workspace = setup.linked.workspace.to_string();
    let started = app.start_github_install(owner, &workspace).await.unwrap();
    let redirect = |page: &str| CompleteGitHubInstallRequest {
        state: state_of(page),
        installation_id: String::new(),
        code: "good-code".to_owned(),
        setup_action: String::new(),
    };
    let choice = app.choose_github_installation(owner, redirect(&started.install_url));
    let options = choice.await.unwrap().installations;

    // Connect the first account.
    if let Some(option) = options.first() {
        let made = app.complete_github_install(owner, redirect(&option.connect_url));
        made.await.unwrap();
    }
    let ids = options.into_iter().map(|option| option.installation_id);
    ids.collect()
}

/// Returns the state in a page of GitHub.
fn state_of(page: &str) -> String {
    let url = reqwest::Url::parse(page).expect("a URL");
    let mut query = url.query_pairs();
    let state = query.find(|(key, _)| key == "state").expect("a state");
    state.1.into_owned()
}

/// Story: the administrator who linked a repository leaves the organization. The next checkout
/// stops the link, and the connection has no administrator any more. Another administrator finds
/// the account in the choice and connects it: the link is active, and its jobs run.
#[sqlx::test(migrations = false)]
async fn another_administrator_connects_the_account_after_a_loss(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    setup.app.set_connection_admin(&setup.connection).await;
    answer_owner(&setup, "none");

    // when
    let failed = setup.run().await;
    let after = setup.link().await;
    let admin = setup.app.connection_admin(&setup.connection).await;
    let choice = choose_and_connect(&setup).await;

    // then
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(after, stopped());
    assert_eq!(admin, None);
    assert_eq!(choice, ["42"]);
    let admin = setup.app.connection_admin(&setup.connection).await;
    assert_eq!(admin, Some(OWNER.0));
    assert_eq!(setup.link().await, active());
    let again = setup.run().await;
    assert!(again.is_ok(), "{again:?}");
}

/// Story: a collaborator gave a repository, and another person administers the connection. The
/// collaborator loses the access, and the next checkout stops the link. The administrator stays,
/// and the account is in the choice until a person connects it again.
#[sqlx::test(migrations = false)]
async fn the_administrator_connects_the_account_after_the_loss_of_another_person(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    answer_owner(&setup, "read");
    let workspace = setup.linked.workspace.to_string();
    let made = setup
        .app
        .install_github(setup.linked.owner, &workspace, 42)
        .await;
    made.unwrap();
    let before = choose_and_connect(&setup).await;
    setup
        .fake
        .replace_github_permission("octo/app", GITHUB_PERSON, "none");

    // when
    let failed = setup.run().await;
    let after = setup.link().await;
    let admin = setup.app.connection_admin(&setup.connection).await;
    let choice = choose_and_connect(&setup).await;

    // then
    assert!(before.is_empty(), "{before:?}");
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(after, stopped());
    assert_eq!(admin, Some(OWNER.0));
    assert_eq!(choice, ["42"]);
    assert_eq!(setup.grant().await.person, OWNER.0);
    assert_eq!(setup.link().await, active());
    let again = setup.run().await;
    assert!(again.is_ok(), "{again:?}");
}

/// A new connect gives the grant again while a check waits for GitHub: the old answer does not
/// end the new grant.
#[sqlx::test(migrations = false)]
async fn a_check_keeps_a_grant_that_a_new_connect_gave(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    setup
        .fake
        .replace_github_permission("octo/app", GITHUB_PERSON, "none");
    let mut connect = setup.app.pool.begin().await.unwrap();
    sqlx::query("UPDATE vcs_repository_grants SET checked_at = now()")
        .execute(&mut *connect)
        .await
        .unwrap();

    // when
    let commit = async {
        while setup.fake.requests_to("GET", PERMISSION).is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        connect.commit().await.unwrap();
    };
    let (run, ()) = tokio::join!(setup.run(), commit);

    // then
    assert!(run.is_err(), "{run:?}");
    assert!(!setup.grant().await.lost);
    assert_eq!(setup.link().await, active());
}
