//! The loop of the streams: the runner connects again after each end of its stream, with a
//! growing wait, until a refusal for good or a stop.

use std::future::Future;
use std::time::{Duration, SystemTime};

use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::{Runner, RunnerError, Settings};
use crate::config::RunnerConfig;
use crate::jobs::JobSet;
use crate::stream::{session, End, Life, Machine, Shared};

/// The first wait before a new connection.
const FIRST_WAIT: Duration = Duration::from_secs(1);

/// The longest wait before a new connection.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// The time of a stream after which the wait starts again from the first wait.
const STABLE: Duration = Duration::from_secs(30);

/// The number of messages of the jobs that wait for a stream.
const INBOX: usize = 10_000;

impl Runner {
    /// Runs the runner until `stop` ends or the server refuses the runner for good. The jobs keep
    /// running while the runner connects again. At the stop, the runner stops its jobs and waits
    /// for them for the cleanup limit.
    pub async fn run(
        &self,
        config: RunnerConfig,
        settings: Settings,
        stop: impl Future<Output = ()>,
    ) -> Result<(), RunnerError> {
        // Share the jobs and their messages between the sessions.
        let (outbox, inbox) = mpsc::channel(INBOX);
        let cleanup_limit = settings.cleanup_limit;
        let mut shared = Shared {
            runner: self.clone(),
            config,
            life: Life::new(settings.stream_life),
            settings,
            jobs: JobSet::default(),
            outbox,
            inbox,
            pending: None,
            machine: Machine::new(),
            started_at: SystemTime::now(),
        };
        let (stopping, stopped) = watch::channel(false);
        let stop = async move {
            stop.await;
            let _ = stopping.send(true);
        };
        tokio::pin!(stop);

        // Open a stream again after each end, with a growing wait.
        let mut wait = FIRST_WAIT;
        let result = loop {
            let start = Instant::now();
            let ended = tokio::select! {
                ended = session(&mut shared, stopped.clone()) => ended,
                () = &mut stop => Ok(End::Closed),
            };
            if *stopped.borrow() {
                break Ok(());
            }
            match ended {
                // The runner closed the stream to open a new one: it does not wait.
                Ok(End::Renewed) => {
                    wait = FIRST_WAIT;
                    continue;
                }
                Err(RunnerError::Refused(reason)) => break Err(RunnerError::Refused(reason)),
                Err(RunnerError::Disabled(reason)) => {
                    tracing::warn!(
                        %reason,
                        "the app is disabled: the runner waits"
                    );
                    shared.jobs.cancel_all();
                }
                Err(error) => tracing::warn!(%error, "the stream ended"),
                Ok(End::Closed) => {}
            }
            if start.elapsed() > STABLE {
                wait = FIRST_WAIT;
            }
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = &mut stop => break Ok(()),
            }
            wait = (wait * 2).min(LONGEST_WAIT);
        };

        // Stop the jobs, and wait for their end at most for the cleanup limit.
        shared.jobs.cancel_all();
        let deadline = Instant::now() + cleanup_limit;
        while !shared.jobs.is_empty() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        result
    }
}
