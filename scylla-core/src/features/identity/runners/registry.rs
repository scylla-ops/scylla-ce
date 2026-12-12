//! The open streams of the runners on this server: at most one stream for each runner, its
//! workspace, its name, its version and its features, and the commands that the server sends
//! to a stream.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use scylla_domain::identity::apps::AppId;
use scylla_domain::identity::runners::{fits, RunnerLabels, Unfit};
use scylla_domain::projects::jobs::JobId;
use scylla_domain::tenancy::workspaces::WorkspaceId;
use tokio::sync::mpsc;

/// The number of commands that wait for a busy stream.
const COMMANDS: usize = 64;

/// A command of the server to the stream of a runner.
#[derive(Debug)]
pub(crate) enum Command {
    /// End the stream with `ABORTED` and a reason.
    Stop(&'static str),
    /// Tell the runner to stop a job.
    Cancel(JobId),
    /// Look for pending jobs.
    Wake,
}

/// The open streams, in memory: the server is one instance.
#[derive(Default)]
pub(crate) struct Registry {
    /// The open stream of each runner.
    streams: Mutex<HashMap<AppId, Entry>>,
    /// The number of the next stream.
    next: AtomicU64,
}

/// An open stream.
struct Entry {
    /// The number of the stream, so a closed stream never removes a newer one.
    number: u64,
    /// The commands to the stream.
    commands: mpsc::Sender<Command>,
    /// The workspace of the runner.
    workspace: WorkspaceId,
    /// The runner, from its hello.
    runner: Online,
}

/// A runner with an open stream, as its hello tells it.
#[derive(Clone, Debug)]
pub(crate) struct Online {
    /// The display name of the App.
    pub(crate) name: String,
    /// The version of the runner.
    pub(crate) version: String,
    /// Why the runner cannot get the code of a job, or `None` if it can.
    pub(crate) checkout_gap: Option<Unfit>,
    /// `true` if the runner has a container runtime.
    pub(crate) containers: bool,
    /// `true` if the runner runs the conditional nodes.
    pub(crate) conditions: bool,
    /// The labels of the host of the runner.
    pub(crate) automatic_labels: RunnerLabels,
    /// The labels that the admins gave to the App.
    pub(crate) labels: RunnerLabels,
}

/// The features that a job needs from a runner, or that a runner has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Features {
    /// `true` if the job needs a container runtime.
    pub(crate) containers: bool,
    /// `true` if the job needs the code before its first node.
    pub(crate) checkout: bool,
    /// `true` if the job has a switch, a merge or an `error` need.
    pub(crate) conditions: bool,
}

/// The ticket of an open stream: its number and its commands.
pub(crate) struct Ticket {
    /// The number of the stream.
    pub(crate) number: u64,
    /// The commands. The end of the channel stops the stream.
    pub(crate) commands: mpsc::Receiver<Command>,
}

impl Registry {
    /// Records the stream of a runner of a workspace, and stops its previous stream.
    pub(crate) fn open(&self, app: AppId, workspace: WorkspaceId, runner: Online) -> Ticket {
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let (sender, commands) = mpsc::channel(COMMANDS);
        let entry = Entry {
            number,
            commands: sender,
            workspace,
            runner,
        };
        if let Some(previous) = self.streams().insert(app, entry) {
            let _ = previous
                .commands
                .try_send(Command::Stop("another stream of the runner opened"));
        }
        Ticket { number, commands }
    }

    /// Forgets a stream that ended, unless a newer stream of the runner replaced it.
    pub(crate) fn close(&self, app: AppId, number: u64) {
        let mut streams = self.streams();
        if streams
            .get(&app)
            .is_some_and(|entry| entry.number == number)
        {
            streams.remove(&app);
        }
    }

    /// Stops the stream of a runner, if it has one. The stream stops even if its channel is
    /// full: the end of the channel stops it too.
    pub(crate) fn stop(&self, app: AppId, reason: &'static str) {
        if let Some(entry) = self.streams().remove(&app) {
            let _ = entry.commands.try_send(Command::Stop(reason));
        }
    }

    /// Tells the stream of a runner to stop a job. A lost command is safe: each later message
    /// of the runner about the job gets a cancel.
    pub(crate) fn cancel(&self, app: AppId, job: JobId) {
        if let Some(entry) = self.streams().get(&app) {
            let _ = entry.commands.try_send(Command::Cancel(job));
        }
    }

    /// Tells each stream to look for pending jobs.
    pub(crate) fn wake_all(&self) {
        for entry in self.streams().values() {
            let _ = entry.commands.try_send(Command::Wake);
        }
    }

    /// Keeps the new labels that the admins gave to a runner with an open stream, and tells each
    /// stream to look for pending jobs: a job can fit the runner now.
    pub(crate) fn relabel(&self, app: AppId, labels: RunnerLabels) {
        if let Some(entry) = self.streams().get_mut(&app) {
            entry.runner.labels = labels;
        }
        self.wake_all();
    }

    /// Returns `true` if the runner has an open stream.
    pub(crate) fn is_connected(&self, app: AppId) -> bool {
        self.streams().contains_key(&app)
    }

    /// Returns the runners of a workspace with an open stream.
    pub(crate) fn connected_in(&self, workspace: WorkspaceId) -> Vec<AppId> {
        self.streams()
            .iter()
            .filter(|(_, entry)| entry.workspace == workspace)
            .map(|(app, _)| *app)
            .collect()
    }

    /// Returns `true` if a runner of the workspace with each feature and each label that a job
    /// needs has an open stream.
    pub(crate) fn can_serve(
        &self,
        workspace: WorkspaceId,
        needs: Features,
        labels: &RunnerLabels,
    ) -> bool {
        self.streams().values().any(|entry| {
            entry.workspace == workspace
                && (entry.runner.containers || !needs.containers)
                && (entry.runner.checkout_gap.is_none() || !needs.checkout)
                && (entry.runner.conditions || !needs.conditions)
                && fits(labels, &entry.runner.automatic_labels, &entry.runner.labels)
        })
    }

    /// Returns the runners of the workspace with an open stream that cannot get the code of a
    /// job, in the order of their ids.
    pub(crate) fn without_checkout(&self, workspace: WorkspaceId) -> Vec<(AppId, Online)> {
        let mut runners: Vec<(AppId, Online)> = self
            .streams()
            .iter()
            .filter(|(_, entry)| entry.workspace == workspace)
            .filter(|(_, entry)| entry.runner.checkout_gap.is_some())
            .map(|(app, entry)| (*app, entry.runner.clone()))
            .collect();
        runners.sort_by_key(|(app, _)| app.to_string());
        runners
    }

    /// Locks the map. A panic in another holder leaves the map usable.
    fn streams(&self) -> MutexGuard<'_, HashMap<AppId, Entry>> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
