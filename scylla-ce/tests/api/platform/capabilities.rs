//! The tests of `CapabilityService` in the Community edition.

use scylla_core::api::ServeOptions;
use scylla_testkit::TestApp;
use sqlx::PgPool;

use crate::app;

/// The Community edition reports its name, no optional feature, the version text of its build and
/// the image of the runner of the bare version.
#[sqlx::test(migrations = false)]
async fn get_capabilities_reports_the_community_edition(pool: PgPool) {
    // given
    let app = app(pool).await;

    // when
    let response = app.get_capabilities().await.unwrap();

    // then
    assert_eq!(response.edition, "community");
    assert!(response.capabilities.is_empty());
    assert_eq!(response.version, scylla_proto::version::text());
    assert_eq!(
        response.agent_image,
        format!(
            "ghcr.io/scylla-ops/scylla-runner:{}",
            env!("CARGO_PKG_VERSION")
        )
    );
}

/// The settings of the server replace the image of the runner.
#[sqlx::test(migrations = false)]
async fn get_capabilities_gives_the_image_of_the_settings(pool: PgPool) {
    // given
    let options = ServeOptions {
        runner_image: "registry.example.com/runner:7".to_owned(),
        ..ServeOptions::default()
    };
    let app = TestApp::spawn_with(pool, scylla_ce::edition(), options).await;

    // when
    let response = app.get_capabilities().await.unwrap();

    // then
    assert_eq!(response.agent_image, "registry.example.com/runner:7");
}
