//! What each node of a job shares: the job, the hooks and the session, the cancel, and the logs of
//! the runner.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use scylla_proto::agents::v1::EventKind;
use tokio::sync::watch;
use tokio::time::Instant;

use super::events::{self, Event, Outbox};
use crate::extend::{Job, Log, Session};
use crate::runner::Runner;

/// What each node of a job shares.
#[derive(Clone)]
pub(super) struct JobContext {
    /// The job.
    pub(super) job: Job,
    /// The runner, with its hooks and its executor.
    pub(super) runner: Runner,
    /// The messages to the server.
    pub(super) outbox: Outbox,
    /// The instant of the cancel of the job, or `None` while it runs.
    pub(super) cancel: watch::Receiver<Option<Instant>>,
    /// The time of the cleanup calls after a cancel.
    pub(super) cleanup_limit: Duration,
    /// The logs of the node `.runner`.
    pub(super) log: Log,
    /// The session of the executor, after its open.
    pub(super) session: Option<Arc<dyn Session>>,
    /// The first image that a node of the job used, for the delete of the work folder.
    pub(super) used_image: Arc<Mutex<Option<String>>>,
}

impl JobContext {
    /// Returns `true` after a cancel of the job.
    pub(super) fn is_cancelled(&self) -> bool {
        self.cancel.borrow().is_some()
    }

    /// Sends an event of the job, unless the job is cancelled.
    pub(super) async fn send(&self, kind: EventKind, event: Event<'_>) {
        if !self.is_cancelled() {
            events::send(&self.outbox, &self.job.id, kind, event).await;
        }
    }

    /// Sends the skip of a node.
    pub(super) async fn skip(&self, node: &str) {
        let event = Event {
            node,
            ..Event::default()
        };
        self.send(EventKind::NodeSkipped, event).await;
    }
}
