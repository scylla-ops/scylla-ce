//! The tests of a read of a linked repository at the same time as a connect of its account: the two
//! change the connection and the grant of the repository, and none fails. A poll that moves the link
//! to the polling mode waits too.

use std::time::Duration;

use scylla_testkit::{GrantRow, TestApp, GITHUB_PERSON};
use serde_json::json;
use sqlx::PgPool;

use super::assert_reason;
use super::settle::{grant, setup, Setup};

/// Waits until a statement of the test database waits for a lock.
async fn wait_for_a_lock(app: &TestApp) {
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

/// Reads the branches of the linked repository while another transaction changes the connection, then
/// gives the repository to `GITHUB_PERSON`, as a connect does. Returns the result of the read and the
/// grants.
async fn read_during_a_connect(setup: &Setup) -> (Result<(), tonic::Status>, Vec<GrantRow>) {
    // Change the connection.
    let app = &setup.app;
    let mut connect = app.pool.begin().await.unwrap();
    sqlx::query("UPDATE vcs_connections SET updated_at = now()")
        .execute(&mut *connect)
        .await
        .unwrap();

    // Give the repository while the read waits.
    let connect = async {
        wait_for_a_lock(app).await;
        sqlx::query(
            "INSERT INTO vcs_repository_grants (connection_id, external_id, person_id, person_login)
             SELECT id, '7', $1, $2 FROM vcs_connections
             ON CONFLICT (connection_id, external_id) DO UPDATE SET checked_at = now()",
        )
        .bind(GITHUB_PERSON.0)
        .bind(GITHUB_PERSON.1)
        .execute(&mut *connect)
        .await
        .expect("the connect gives the repository");
        connect.commit().await.unwrap();
    };
    let (read, ()) = tokio::join!(setup.read(), connect);
    (read.map(|_| ()), setup.grants().await)
}

/// A read that finds the person of the repository waits for the connect.
#[sqlx::test(migrations = false)]
async fn a_proof_waits_for_a_connect(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let identity = setup.app.insert_identity("github", setup.owner, "9001");
    identity.await;

    // when
    let (read, grants) = read_during_a_connect(&setup).await;

    // then
    assert!(read.is_ok(), "{read:?}");
    assert_eq!(grants, [grant(GITHUB_PERSON, false)]);
}

/// A read at the end of the wait of a link waits for the connect, whose grant keeps the link.
#[sqlx::test(migrations = false)]
async fn the_end_of_a_wait_waits_for_a_connect(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    setup.app.set_access_wait(&setup.project, Some(-1)).await;

    // when
    let (read, grants) = read_during_a_connect(&setup).await;

    // then
    assert!(read.is_ok(), "{read:?}");
    assert_eq!(grants, [grant(GITHUB_PERSON, false)]);
    let link = setup.app.link_mode(&setup.project).await;
    assert_eq!(link.state, "active");
}

/// A read that finds the end of an access waits for the connect, whose new grant stays.
#[sqlx::test(migrations = false)]
async fn the_end_of_an_access_waits_for_a_connect(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    app.insert_old_grant(&setup.fake, &setup.project, "none")
        .await;

    // when
    let (read, grants) = read_during_a_connect(&setup).await;

    // then
    assert_reason(read, "REPOSITORY_NOT_VISIBLE");
    assert_eq!(grants, [grant(GITHUB_PERSON, false)]);
}

/// A poll that moves a link and its connection to the polling mode waits for a connect, which can
/// change the link in this time.
#[sqlx::test(migrations = false)]
async fn a_move_to_polling_waits_for_a_connect(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    app.insert_grant(&setup.connection, "7", GITHUB_PERSON)
        .await;
    for name in ["branches", "pulls"] {
        app.insert_poll_state(&setup.project, name, None).await;
    }
    setup
        .fake
        .answer_github_heads("octo/app", &[("main", "a1")], json!([]), "\"e-1\"");
    let mut connect = app.pool.begin().await.unwrap();
    sqlx::query("UPDATE vcs_connections SET updated_at = now()")
        .execute(&mut *connect)
        .await
        .unwrap();

    // when
    app.poll_now(&setup.project).await;
    wait_for_a_lock(app).await;
    let changed = sqlx::query("UPDATE repository_links SET updated_at = now()")
        .execute(&mut *connect)
        .await;
    connect.commit().await.unwrap();

    // then
    assert!(changed.is_ok(), "{changed:?}");
    let link = app.wait_for_link_mode(&setup.project, "polling").await;
    assert_eq!(link.reason, "WEBHOOKS_NOT_ARRIVING");
    let connection = app.connection_mode(&setup.connection).await;
    assert_eq!(connection.delivery_mode, "polling");
}
