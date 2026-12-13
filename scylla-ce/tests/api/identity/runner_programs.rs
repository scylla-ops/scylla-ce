//! The tests of the program of a runner in its hello: the program, its version and the labels
//! that it suggests, their checks, and the hello of a runner of 0.7.7 that tells none.

use scylla_domain::identity::actors::ActorId;
use scylla_proto::agents::v1::open_stream_response::Message as Down;
use scylla_proto::apps::v1::Host;
use scylla_testkit::TestApp;
use sqlx::PgPool;
use tonic::Status;

use super::runners::{hello_of, host, next};
use crate::{app, assert_invalid_field};

/// The host of a runner of another program, with its version and its suggested labels.
fn custom_host() -> Host {
    Host {
        program: " acme-k8s-runner ".to_owned(),
        program_version: " 1.2.3 ".to_owned(),
        suggested_labels: vec!["deploy".to_owned(), " gpu ".to_owned()],
        ..host()
    }
}

/// Opens the stream of a new runner of a user, sends a hello with this host, and returns the
/// first answer of the server.
async fn first_answer(app: &TestApp, user: ActorId, host: Host) -> Result<Down, Status> {
    let workspace = app.workspace_of(user).await;
    let (_, token) = app.app_in(user, workspace, true).await;
    let (sender, mut stream) = app.open_stream(&token).await.unwrap();
    sender.send(hello_of(host)).await.unwrap();
    next(&mut stream).await
}

/// The hello records the program, its version and the suggested labels, trimmed. `GetApp` and
/// `ListApps` return them. A later hello with no program, as from a runner of 0.7.7, clears them.
#[sqlx::test(migrations = false)]
async fn open_stream_records_the_program_and_the_suggested_labels(pool: PgPool) {
    // given
    let app = app(pool).await;
    let user = app.user().await;
    let workspace = app.workspace_of(user).await;
    let (key, token) = app.app_in(user, workspace, true).await;
    let (sender, mut stream) = app.open_stream(&token).await.unwrap();

    // when
    sender.send(hello_of(custom_host())).await.unwrap();
    assert!(matches!(next(&mut stream).await, Ok(Down::Welcome(_))));
    let read = app.get_app(user, &key.app).await.unwrap().app.unwrap();
    let listed = app.list_apps(user, workspace, Some(true), 10, "").await;
    let token = app.exchange(key.assertion(60)).await.unwrap();
    let (old_sender, mut old_stream) = app.open_stream(&token).await.unwrap();
    old_sender.send(hello_of(host())).await.unwrap();
    assert!(matches!(next(&mut old_stream).await, Ok(Down::Welcome(_))));
    let old = app.get_app(user, &key.app).await.unwrap().app.unwrap();

    // then
    let listed = listed.unwrap().apps.remove(0);
    for host in [read.host.unwrap(), listed.host.unwrap()] {
        assert_eq!(host.program, "acme-k8s-runner");
        assert_eq!(host.program_version, "1.2.3");
        assert_eq!(host.suggested_labels, ["deploy", "gpu"]);
        assert_eq!(host.version, "1.0.0");
    }
    let old = old.host.unwrap();
    assert!(old.program.is_empty() && old.program_version.is_empty());
    assert!(old.suggested_labels.is_empty());
}

/// A suggested label has the form of a label, a runner suggests at most 16, and the refusal of
/// the hello names the field.
#[sqlx::test(migrations = false)]
async fn open_stream_checks_the_suggested_labels(pool: PgPool) {
    // given
    let app = app(pool).await;
    let user = app.user().await;
    let bad = Host {
        suggested_labels: vec!["deploy".to_owned(), "Not ok".to_owned()],
        ..host()
    };
    let many = Host {
        suggested_labels: (0..17).map(|n| format!("l{n}")).collect(),
        ..host()
    };

    // when
    let bad = first_answer(&app, user, bad).await;
    let many = first_answer(&app, user, many).await;

    // then
    let field = "hello.host.suggested_labels";
    assert_invalid_field(&bad.unwrap_err(), field);
    assert_invalid_field(&many.unwrap_err(), field);
}

/// The program and its version follow the rule of the other texts of a host: one line of at most
/// 100 characters. The refusal of the hello names the field.
#[sqlx::test(migrations = false)]
async fn open_stream_checks_the_program(pool: PgPool) {
    // given
    let app = app(pool).await;
    let user = app.user().await;
    let two_lines = Host {
        program: "acme\nrunner".to_owned(),
        ..host()
    };
    let long = Host {
        program_version: "1".repeat(101),
        ..host()
    };

    // when
    let two_lines = first_answer(&app, user, two_lines).await;
    let long = first_answer(&app, user, long).await;

    // then
    assert_invalid_field(&two_lines.unwrap_err(), "hello.host.program");
    assert_invalid_field(&long.unwrap_err(), "hello.host.program_version");
}
