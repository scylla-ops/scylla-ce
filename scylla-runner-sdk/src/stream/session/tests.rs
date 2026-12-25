//! The tests of a session against the fake server: the refusal of a proxy, the refusal of the
//! server, the limit of each answer, and an open stream with no limit.

use tokio::sync::watch;

use super::*;
use crate::identity::fake::{self, Answer, Call, Fake};

/// Makes what a session needs, for the server of this URL. One message of a job waits for the
/// stream: the server gets it after the hello, when the opening is complete.
fn shared(url: &str) -> Shared {
    let (outbox, inbox) = mpsc::channel(8);
    outbox
        .try_send(OpenStreamRequest { message: None })
        .unwrap();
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
        let fake = fake::start(&[(call, Answer::Plain(403))]);

        // when
        let ended = run(&fake.url).await;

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
            let fake = fake::start(&[(call, Answer::Refusal(http, Code::PermissionDenied))]);

            // when
            let ended = run(&fake.url).await;

            // then
            assert!(
                matches!(ended, Err(RunnerError::Refused(_))),
                "{call:?} with HTTP {http}: {ended:?}"
            );
        }
    }
}

/// Waits until the server gets the message of the job, after the hello.
async fn opened(fake: &mut Fake) {
    fake.reached(Call::Message).await;
    fake.reached(Call::Message).await;
}

/// Checks that a session failed at the limit of this step.
fn assert_no_answer(ended: &Result<End, RunnerError>, step: &str) {
    let Err(RunnerError::Connection(text)) = ended else {
        panic!("{ended:?}");
    };
    assert_eq!(*text, format!("{step}: no answer in 20 seconds"));
}

/// An exchange with no answer ends at the limit.
#[tokio::test]
async fn session_with_no_answer_to_the_exchange_ends_at_the_limit() {
    // given
    let mut fake = fake::start(&[(Call::Exchange, Answer::Silence)]);
    let url = fake.url.clone();

    // when
    let ended = fake::pause_after(fake.reached(Call::Exchange), run(&url)).await;

    // then
    assert_no_answer(&ended, "the exchange of the key for a token");
}

/// An opening of the stream with no answer ends at the limit.
#[tokio::test]
async fn session_with_no_answer_to_the_opening_ends_at_the_limit() {
    // given
    let mut fake = fake::start(&[(Call::Open, Answer::Silence)]);
    let url = fake.url.clone();

    // when
    let ended = fake::pause_after(fake.reached(Call::Open), run(&url)).await;

    // then
    assert_no_answer(&ended, "the opening of the stream");
}

/// A renewal of the token with no answer ends the session at the limit.
#[tokio::test]
async fn session_with_no_answer_to_the_renewal_ends_at_the_limit() {
    // given
    let script = [
        (Call::Exchange, Answer::Good),
        (Call::Exchange, Answer::Silence),
    ];
    let mut fake = fake::start_with(0, &script);
    let url = fake.url.clone();

    // when
    let ended = fake::pause_after(opened(&mut fake), run(&url)).await;

    // then
    assert_no_answer(&ended, "the exchange of the key for a token");
}

/// An open stream with no message has no limit.
#[tokio::test]
async fn session_with_no_message_stays_open() {
    // given
    let mut fake = fake::start(&[]);
    let url = fake.url.clone();
    let hour = async {
        opened(&mut fake).await;
        tokio::time::pause();
        tokio::time::sleep(Duration::from_secs(3600)).await;
    };

    // when
    let ended = tokio::select! {
        ended = run(&url) => Some(ended),
        () = hour => None,
    };

    // then
    assert!(ended.is_none(), "{ended:?}");
}
