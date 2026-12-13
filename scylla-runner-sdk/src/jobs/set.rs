//! The running jobs of the runner, each with the signal that stops it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use scylla_proto::agents::v1::Dispatch;
use tokio::sync::watch;
use tokio::time::Instant;

use super::checkout::Git;
use super::events::Outbox;
use super::job;
use crate::runner::{Runner, Settings};

/// The cancel signal of a job: the instant of its cancel, or `None` while it runs.
type Cancel = watch::Sender<Option<Instant>>;

/// The running jobs. A clone shares the same jobs.
#[derive(Clone, Default)]
pub(crate) struct JobSet {
    /// The cancel signal of each running job, by its id.
    jobs: Arc<Mutex<HashMap<String, Cancel>>>,
}

/// Removes a job from the set at the end of its task, also after a panic.
struct Leave {
    /// The set of the job.
    set: JobSet,
    /// The id of the job.
    id: String,
}

impl Drop for Leave {
    fn drop(&mut self) {
        self.set.jobs().remove(&self.id);
    }
}

impl JobSet {
    /// Starts a job in a task, unless it runs already, with the git that the hello found. The
    /// job leaves the set at its end.
    pub(crate) fn start(
        &self,
        dispatch: Dispatch,
        runner: Runner,
        settings: Settings,
        git: Option<Git>,
        outbox: Outbox,
    ) {
        let Some(id) = dispatch.job_id.as_ref().map(|id| id.value.clone()) else {
            return;
        };
        let (stop, stopped) = watch::channel(None);
        {
            let mut jobs = self.jobs();
            if jobs.contains_key(&id) {
                return;
            }
            jobs.insert(id.clone(), stop);
        }
        let leave = Leave {
            set: self.clone(),
            id,
        };
        tokio::spawn(async move {
            let _leave = leave;
            job::run(dispatch, runner, &settings, git, &outbox, stopped).await;
        });
    }

    /// Stops a running job. Its nodes stop, and it sends no more event.
    pub(crate) fn cancel(&self, id: &str) {
        if let Some(stop) = self.jobs().get(id) {
            cancel(stop);
        }
    }

    /// Stops each running job.
    pub(crate) fn cancel_all(&self) {
        for stop in self.jobs().values() {
            cancel(stop);
        }
    }

    /// Returns the ids of the running jobs.
    pub(crate) fn running(&self) -> Vec<String> {
        self.jobs().keys().cloned().collect()
    }

    /// Returns `true` while a job runs.
    pub(crate) fn is_empty(&self) -> bool {
        self.jobs().is_empty()
    }

    /// Locks the map. A panic in another holder leaves the map usable.
    fn jobs(&self) -> MutexGuard<'_, HashMap<String, Cancel>> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Sets the instant of the cancel of a job, one time.
fn cancel(stop: &Cancel) {
    stop.send_if_modified(|at| at.is_none() && at.replace(Instant::now()).is_none());
}
