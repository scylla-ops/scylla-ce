//! The calls of the hooks and of the executor: a panic becomes a reason, a stop gives the call 5
//! seconds, and a cleanup call ends at the cleanup limit after a cancel.

use std::any::Any;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::task::Poll;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

use crate::extend::Error;

/// The time that a call has to return after its stop signal.
const GRACE: Duration = Duration::from_secs(5);

/// How a call ended.
pub(super) enum Called<T> {
    /// The call returned.
    Returned(Result<T, Error>),
    /// The call panicked, with the message of the panic.
    Panicked(String),
    /// The call returned in the grace, after its stop signal.
    Late(Result<T, Error>),
    /// The call stopped, or the runner dropped it.
    Stopped,
}

/// Makes a call and runs it until its end. When `trigger` ends first, it sends the stop signal,
/// gives the call 5 seconds to return late, then drops it.
pub(super) async fn call<T, F>(
    make: impl FnOnce() -> F,
    stop: watch::Sender<bool>,
    trigger: impl Future<Output = ()>,
) -> Called<T>
where
    F: Future<Output = Result<T, Error>>,
{
    let future = caught(make);
    tokio::pin!(future, trigger);
    tokio::select! {
        ended = &mut future => return returned(ended),
        () = &mut trigger => {}
    }
    let _ = stop.send(true);
    match tokio::time::timeout(GRACE, future).await {
        Ok(Ok(result)) => Called::Late(result),
        _ => Called::Stopped,
    }
}

/// Makes a cleanup call and runs it until its end. A cancel sends the stop signal, and the runner
/// drops the call at the cleanup limit after the cancel, and logs it with the name of the call.
pub(super) async fn cleanup<T, F>(
    what: &str,
    make: impl FnOnce() -> F,
    stop: watch::Sender<bool>,
    cancel: &watch::Receiver<Option<Instant>>,
    limit: Duration,
) -> Called<T>
where
    F: Future<Output = Result<T, Error>>,
{
    let future = caught(make);
    tokio::pin!(future);
    let at = tokio::select! {
        ended = &mut future => return returned(ended),
        at = cancelled(cancel) => at,
    };
    let _ = stop.send(true);
    match tokio::time::timeout_at(at + limit, future).await {
        Ok(ended) => returned(ended),
        Err(_) => {
            tracing::warn!(
                call = what,
                "a cleanup call did not end at the cleanup limit: the runner drops it"
            );
            Called::Stopped
        }
    }
}

/// Waits for the cancel of a job, and returns its instant. A job with no cancel waits for ever.
pub(super) async fn cancelled(cancel: &watch::Receiver<Option<Instant>>) -> Instant {
    let mut cancel = cancel.clone();
    let at = cancel
        .wait_for(Option::is_some)
        .await
        .ok()
        .and_then(|at| *at);
    match at {
        Some(at) => at,
        None => std::future::pending().await,
    }
}

/// Sorts the end of a call.
fn returned<T>(ended: Result<Result<T, Error>, String>) -> Called<T> {
    match ended {
        Ok(result) => Called::Returned(result),
        Err(message) => Called::Panicked(message),
    }
}

/// Makes a future and polls it. Returns the message of a panic in the make or in a poll.
async fn caught<F: Future>(make: impl FnOnce() -> F) -> Result<F::Output, String> {
    let future = std::panic::catch_unwind(AssertUnwindSafe(make))
        .map_err(|payload| message(payload.as_ref()))?;
    let mut future = std::pin::pin!(future);
    std::future::poll_fn(|context| {
        match std::panic::catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(context))) {
            Ok(Poll::Ready(output)) => Poll::Ready(Ok(output)),
            Ok(Poll::Pending) => Poll::Pending,
            Err(payload) => Poll::Ready(Err(message(payload.as_ref()))),
        }
    })
    .await
}

/// Returns the text of a panic.
pub(super) fn message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with no message".to_owned())
}
