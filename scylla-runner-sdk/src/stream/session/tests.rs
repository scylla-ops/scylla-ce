//! The tests of a session against the fake server: the refusal of a proxy, and the refusal of the
//! server.

use tokio::sync::watch;

use super::*;
use crate::identity::fake::{self, Answer, Call};

/// Makes what a session needs, for the server of this URL.
fn shared(url: &str) -> Shared {
    let (outbox, inbox) = mpsc::channel(8);
    Shared {
        runner: Runner::builder().build().unwrap(),
        config: RunnerConfig {
            url: url.to_owned(),
            app_id: "app".to_owned(),
            key_id: "key".to_owned(),
            private_key: hex::encode([7; 32]),
        },
        settings: Settings::new("work"),
        jobs: JobSet::default(),
        life: Life::new(None),
        outbox,
        inbox,
        pending: None,
        machine: Machine::new(),
        started_at: SystemTime::now(),
    }
}

/// Runs a session until its end, with no stop of the runner.
async fn run(url: &str) -> Result<End, RunnerError> {
    let (_stop, stopped) = watch::channel(false);
    session(&mut shared(url), stopped).await
}

/// The HTTP 403 of a proxy is a connection failure, for the exchange and for the opening.
#[tokio::test]
async fn session_with_the_refusal_of_a_proxy_is_a_connection_failure() {
    for call in [Call::Exchange, Call::Open] {
        // given
        let url = fake::start(&[(call, Answer::Plain(403))]);

        // when
        let ended = run(&url).await;

        // then
        let Err(RunnerError::Connection(text)) = &ended else {
            panic!("{call:?}: {ended:?}");
        };
        assert!(text.contains("HTTP 403"), "{call:?}: {text}");
    }
}

/// The refusal of the server stops the runner, also with no details and with an HTTP error.
#[tokio::test]
async fn session_with_the_refusal_of_the_server_is_a_refusal() {
    for call in [Call::Exchange, Call::Open] {
        for http in [200, 403] {
            // given
            let url = fake::start(&[(call, Answer::Refusal(http, Code::PermissionDenied))]);

            // when
            let ended = run(&url).await;

            // then
            assert!(
                matches!(ended, Err(RunnerError::Refused(_))),
                "{call:?} with HTTP {http}: {ended:?}"
            );
        }
    }
}
