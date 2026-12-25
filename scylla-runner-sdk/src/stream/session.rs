//! One session of the stream: a token, the hello, the messages in both directions, the samples
//! of the machine at the interval of the welcome, the renewal of the token before its expiry, and
//! the end of the stream before the age at which a proxy cuts it.

#[cfg(test)]
mod tests;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use scylla_proto::agents::v1::agent_service_client::AgentServiceClient;
use scylla_proto::agents::v1::open_stream_request::Message as Up;
use scylla_proto::agents::v1::open_stream_response::Message as Down;
use scylla_proto::agents::v1::{Hello, OpenStreamRequest, OpenStreamResponse, Renew};
use scylla_proto::common::v1::Id;
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep_until, timeout, Instant};
use tokio_stream::wrappers::ReceiverStream;
use tonic::metadata::MetadataValue;
use tonic::{Code, Request, Streaming};

use super::host::host;
use super::life::Life;
use super::machine::{tick, timer, Machine};
use super::protocol;
use crate::config::RunnerConfig;
use crate::identity::{answer_in_time, connect, token};
use crate::jobs::{Git, JobSet, Outbox};
use crate::runner::{Runner, RunnerError, Settings};

/// The time before the expiry of a token when the runner renews it.
const RENEW_BEFORE: i64 = 60;

/// The longest wait for the last messages of the server, after the runner closed its side of the
/// stream.
const LAST_MESSAGES: Duration = Duration::from_secs(10);

/// How a session ended with no error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// The server or the runner closed the stream.
    Closed,
    /// The runner closed the stream at the limit of its life, to open a new one at once.
    Renewed,
}

/// What the sessions of the runner share.
pub(crate) struct Shared {
    /// The runner, with its hooks and its executor.
    pub(crate) runner: Runner,
    /// The file of the runner.
    pub(crate) config: RunnerConfig,
    /// The settings.
    pub(crate) settings: Settings,
    /// The running jobs.
    pub(crate) jobs: JobSet,
    /// The life of the streams.
    pub(crate) life: Life,
    /// The sender of the messages of the jobs.
    pub(crate) outbox: Outbox,
    /// The messages of the jobs, that wait for a stream.
    pub(crate) inbox: mpsc::Receiver<OpenStreamRequest>,
    /// A message that a closed stream did not take.
    pub(crate) pending: Option<OpenStreamRequest>,
    /// The machine, for the samples of its use.
    pub(crate) machine: Machine,
    /// The start of the runner.
    pub(crate) started_at: SystemTime,
}

/// Runs one session until the stream ends or the runner stops. A refusal for good gives an
/// error `Refused`. At the limit of the life of the stream, the runner closes its side, reads the
/// last messages of the server, and the session ends as `Renewed`.
pub(crate) async fn session(
    shared: &mut Shared,
    mut stop: watch::Receiver<bool>,
) -> Result<End, RunnerError> {
    // Get a token, find the git of the machine, and open the stream with the hello.
    let channel = connect(&shared.config.url).await?;
    let mut current = token(channel.clone(), &shared.config).await?;
    let (up, messages) = mpsc::channel(64);
    let running = shared
        .jobs
        .running()
        .into_iter()
        .map(|value| Id { value })
        .collect();
    let git = Git::detect().await;
    let machine = &mut shared.machine;
    let hello = Hello {
        host: Some(host(
            &shared.runner,
            &shared.settings,
            git,
            machine,
            shared.started_at,
        )),
        running_jobs: running,
        conditional_nodes: true,
    };
    let _ = up.send(message(Up::Hello(hello))).await;
    let mut request = Request::new(ReceiverStream::new(messages));
    let bearer = MetadataValue::try_from(format!("Bearer {}", current.value))
        .map_err(|error| RunnerError::Connection(error.to_string()))?;
    request.metadata_mut().insert("authorization", bearer);
    let mut client = AgentServiceClient::new(channel.clone());
    let mut down = answer_in_time("the opening of the stream", client.open_stream(request))
        .await?
        .map_err(|status| protocol::refusal(&status, &shared.runner, &shared.config.url))?
        .into_inner();
    tracing::info!(app = %shared.config.app_id,
        "the stream is open"
    );
    let opened = Instant::now();
    let limit = shared.life.limit().map(|limit| opened + limit);

    // Answer the server, send the messages of the jobs and the samples, and renew the token.
    let mut samples = None;
    loop {
        let renew = renew_at(current.expires_at);
        tokio::select! {
            received = down.message() => match received {
                Ok(Some(response)) => {
                    if let Some(Down::Welcome(welcome)) = &response.message {
                        samples = timer(welcome.metrics_interval_seconds);
                    }
                    answer(shared, git, response.message);
                }
                Ok(None) => return Ok(End::Closed),
                Err(status) if matches!(status.code(), Code::Unauthenticated | Code::Aborted) => {
                    tracing::info!(reason = status.message(),
                        "the server closed the stream"
                    );
                    return Ok(End::Closed);
                }
                Err(status) => {
                    shared.life.cut(opened.elapsed());
                    return Err(protocol::refusal(&status, &shared.runner, &shared.config.url));
                }
            },
            next = next(shared) => {
                let Some(next) = next else { return Ok(End::Closed) };
                if let Err(error) = up.send(next).await {
                    shared.pending = Some(error.0);
                    return Ok(End::Closed);
                }
            }
            () = at(limit) => {
                tracing::info!("the stream is at the limit of its life: the runner opens a new one"
                );
                drop(up);
                last_messages(shared, git, &mut down).await;
                return Ok(End::Renewed);
            }
            () = tick(&mut samples) => {
                let sample = shared.machine.sample();
                let _ = up.send(message(Up::Metrics(sample))).await;
            }
            () = sleep_until(renew) => {
                current = token(channel.clone(), &shared.config).await?;
                let renew = Renew { token: current.value.clone() };
                let _ = up.send(message(Up::Renew(renew))).await;
            }
            () = async { let _ = stop.wait_for(|stop| *stop).await; } => return Ok(End::Closed),
        }
    }
}

/// Waits for an instant, or for ever with no instant.
async fn at(instant: Option<Instant>) {
    match instant {
        Some(instant) => sleep_until(instant).await,
        None => std::future::pending().await,
    }
}

/// Reads the messages of the server until it ends the stream, after the runner closed its side.
/// The server reads each message of the runner before it ends the stream, so no message is lost
/// in either direction.
async fn last_messages(
    shared: &Shared,
    git: Option<Git>,
    down: &mut Streaming<OpenStreamResponse>,
) {
    let read = async {
        while let Ok(Some(response)) = down.message().await {
            answer(shared, git, response.message);
        }
    };
    if timeout(LAST_MESSAGES, read).await.is_err() {
        tracing::warn!("the server did not end the stream that the runner closed");
    }
}

/// Acts on a message of the server: the welcome tells if the runner is older than the server, a
/// dispatch starts a job with the git of the hello, and a cancel stops one.
fn answer(shared: &Shared, git: Option<Git>, message: Option<Down>) {
    match message {
        Some(Down::Dispatch(dispatch)) => {
            let job = dispatch
                .job_id
                .as_ref()
                .map(|id| id.value.clone())
                .unwrap_or_default();
            tracing::info!(%job, "a job starts");
            let (runner, settings) = (shared.runner.clone(), shared.settings.clone());
            shared
                .jobs
                .start(dispatch, runner, settings, git, shared.outbox.clone());
        }
        Some(Down::Cancel(cancel)) => {
            let job = cancel.job_id.map(|id| id.value).unwrap_or_default();
            tracing::info!(%job, "a job stops");
            shared.jobs.cancel(&job);
        }
        Some(Down::Welcome(welcome)) => {
            let range = welcome.agent_protocol.as_ref();
            protocol::check(range, &shared.runner, &shared.config.url);
        }
        Some(Down::Renewed(_)) | None => {}
    }
}

/// Returns the next message of the jobs: the one that a closed stream did not take first.
async fn next(shared: &mut Shared) -> Option<OpenStreamRequest> {
    match shared.pending.take() {
        Some(message) => Some(message),
        None => shared.inbox.recv().await,
    }
}

/// Makes a message of the runner.
fn message(message: Up) -> OpenStreamRequest {
    OpenStreamRequest {
        message: Some(message),
    }
}

/// Returns the instant of the renewal of a token: one minute before its expiry, and at least 5
/// seconds from now.
fn renew_at(expires_at: i64) -> Instant {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs() as i64)
        .unwrap_or_default();
    let left = (expires_at - RENEW_BEFORE - now).max(5);
    Instant::now() + Duration::from_secs(left as u64)
}
