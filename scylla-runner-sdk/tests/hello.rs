//! The tests of the hello against the real server of the Community edition: the program, its
//! version and the suggested labels of the builder, and the defaults of the official program.

pub mod support;

use std::time::Duration;

use scylla_domain::identity::actors::ActorId;
use scylla_proto::apps::v1::Host;
use scylla_runner_sdk::Runner;
use scylla_testkit::TestApp;
use sqlx::PgPool;

/// Starts the runner in the workspace of a new user, waits for its hello, stops the runner, and
/// returns the host that the server stored.
async fn hello(app: &TestApp, runner: Runner) -> Host {
    let owner: ActorId = app.user().await;
    let workspace = app.workspace_of(owner).await;
    let running = support::start(app, owner, runner).await;
    let mut host = None;
    for _ in 0..300 {
        let listed = app.list_apps(owner, workspace, Some(true), 10, "").await;
        host = listed.unwrap().apps.into_iter().find_map(|app| app.host);
        if host.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    running.stop().await;
    host.expect("a hello in 30 seconds")
}

/// The hello carries the program, its version and the suggested labels of the builder. The
/// version of the host stays the version of the library.
#[sqlx::test(migrations = false)]
async fn the_hello_carries_the_program_of_the_builder(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let runner = Runner::builder()
        .program("acme-k8s-runner", "1.2.3")
        .suggest_label("gpu")
        .suggest_label(" deploy ")
        .build()
        .unwrap();

    // when
    let host = hello(&app, runner).await;

    // then
    assert_eq!(host.program, "acme-k8s-runner");
    assert_eq!(host.program_version, "1.2.3");
    assert_eq!(host.suggested_labels, ["gpu", "deploy"]);
    assert_eq!(host.version, scylla_proto::version::text());
}

/// With no call of `program`, the hello tells the official program `scylla-runner` with the
/// version of the library, and no suggested label.
#[sqlx::test(migrations = false)]
async fn the_hello_tells_the_official_program_by_default(pool: PgPool) {
    // given
    let app = support::app(pool).await;
    let runner = Runner::builder().build().unwrap();

    // when
    let host = hello(&app, runner).await;

    // then
    assert_eq!(host.program, "scylla-runner");
    assert_eq!(host.program_version, scylla_proto::version::text());
    assert!(host.suggested_labels.is_empty());
}
