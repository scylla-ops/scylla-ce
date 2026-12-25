//! The tests of the HTTP routes of an edition: they answer on the port of the server, they get the IP
//! address of the client with the rule of the server, and their log line has no address.

use axum::routing::post;
use axum::{Extension, Router};
use scylla_core::api::ServeOptions;
use scylla_core::infra::logs::LogClientIp;
use scylla_extension::ClientIp;
use scylla_testkit::{Logs, TestApp};
use sqlx::PgPool;

/// The address that a proxy forwards.
const FORWARDED: &str = "203.0.113.7";

/// Answers the IP address of the client.
async fn show_ip(Extension(ClientIp(ip)): Extension<ClientIp>) -> String {
    ip.map(|ip| ip.to_string()).unwrap_or_default()
}

/// Starts an edition with the route `/test/ip`, calls it, and returns the answer with the log lines.
async fn call(pool: PgPool, trust_forwarded: bool) -> (String, String) {
    // Start the server with the full address in the log of its own routes.
    let mut options = ServeOptions {
        log_client_ip: LogClientIp::Full,
        ..ServeOptions::default()
    };
    options.accounts.trust_forwarded = trust_forwarded;
    let edition = scylla_core::edition("test")
        .http(|_| Router::new().route("/test/ip", post(show_ip)))
        .build();
    let app = TestApp::spawn_with(pool, edition, options).await;

    // Call the route as a proxy does.
    let logs = Logs::json();
    logs.rearm();
    let answer = reqwest::Client::new()
        .post(format!("http://{}/test/ip", app.addr))
        .header("x-forwarded-for", FORWARDED)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 200);
    (answer.text().await.unwrap(), logs.text())
}

/// A route gets the peer address, and its log line has no address.
#[sqlx::test(migrations = false)]
async fn a_route_of_an_edition_gets_the_peer_address(pool: PgPool) {
    // given
    let trust_forwarded = false;

    // when
    let (ip, log) = call(pool, trust_forwarded).await;

    // then
    assert_eq!(ip, "127.0.0.1");
    assert!(log.contains("POST /test/ip"), "{log}");
    assert!(log.contains("\"ip\":null"), "{log}");
    assert!(
        !log.contains("127.0.0.") && !log.contains(FORWARDED),
        "{log}"
    );
}

/// With a trusted proxy, a route gets the forwarded address.
#[sqlx::test(migrations = false)]
async fn a_route_of_an_edition_gets_the_forwarded_address(pool: PgPool) {
    // given
    let trust_forwarded = true;

    // when
    let (ip, log) = call(pool, trust_forwarded).await;

    // then
    assert_eq!(ip, FORWARDED);
    assert!(!log.contains(FORWARDED), "{log}");
}
