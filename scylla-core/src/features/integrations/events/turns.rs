//! The turns of the events: the events of one repository on one connection run one after the other,
//! in their order of arrival. The turns are in memory: the server is one instance, and a poll finds
//! the heads again after a restart.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use scylla_domain::integrations::connections::VcsConnectionId;
use tokio::sync::Notify;

/// A repository on a connection: the id of the connection, and the id of the repository on the
/// provider.
type Key = (VcsConnectionId, String);

/// The events in work of each repository, oldest first. A repository with no event in work has no
/// entry.
#[derive(Default)]
pub(crate) struct Turns(Mutex<HashMap<Key, VecDeque<Arc<Notify>>>>);

/// The turn of one event. Its drop ends the work of the event, and lets the next event run.
pub(super) struct Turn {
    /// The turns of the server.
    turns: Arc<Turns>,
    /// The repository.
    key: Key,
    /// Tells that each event before this one ended.
    ready: Arc<Notify>,
}

impl Turns {
    /// Takes the turn after the events of the repository that arrived before.
    pub(super) fn take(self: &Arc<Self>, connection: VcsConnectionId, repository: &str) -> Turn {
        let key = (connection, repository.to_owned());
        let ready = Arc::new(Notify::new());
        let mut lines = self.lines();
        let line = lines.entry(key.clone()).or_default();
        if line.is_empty() {
            ready.notify_one();
        }
        line.push_back(Arc::clone(&ready));
        drop(lines);
        Turn {
            turns: Arc::clone(self),
            key,
            ready,
        }
    }

    /// Returns the number of the repositories with an event in work.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.lines().len()
    }

    /// Locks the events in work.
    fn lines(&self) -> MutexGuard<'_, HashMap<Key, VecDeque<Arc<Notify>>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Turn {
    /// Waits for the end of each event before this one. Call it one time.
    pub(super) async fn wait(&self) {
        self.ready.notified().await;
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut lines = self.turns.lines();
        if let Entry::Occupied(mut line) = lines.entry(self.key.clone()) {
            line.get_mut()
                .retain(|ready| !Arc::ptr_eq(ready, &self.ready));
            match line.get().front() {
                Some(next) => next.notify_one(),
                None => drop(line.remove()),
            }
        }
    }
}
