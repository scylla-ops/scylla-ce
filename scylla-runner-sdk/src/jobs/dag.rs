//! The order of the nodes of a job: the runner waits until each need of a node ended, then runs
//! the node if its needs are open, else skips it. A failure that no `error` need takes stops the
//! job.

mod needs;

use std::collections::HashMap;

use scylla_proto::agents::v1::{dispatch_node, DispatchEnv, DispatchNode, EventKind};
use tokio::sync::watch;
use tokio::task::{Id, JoinError, JoinSet};

use super::call;
use super::context::JobContext;
use super::events::Event;
use super::node;
use super::switch;
use crate::extend::Outcome;
use needs::{ended, errors, routed, runs};

/// The state of a node in the run.
#[derive(Clone, PartialEq, Eq)]
enum State {
    /// The node waits for its needs.
    Pending,
    /// The node runs.
    Running,
    /// The node completed, with the ports that a switch opened.
    Completed(Vec<String>),
    /// The node failed after its last attempt, with its error.
    Failed(String),
    /// The node did not run, or stopped.
    Skipped,
}

/// Starts the ready nodes until each node ended. Returns the outcome of the nodes: the first
/// failure, or `Stopped` after a cancel.
pub(super) async fn drive(nodes: &[DispatchNode], context: &JobContext) -> Outcome {
    let (halt, halted) = watch::channel(false);
    let mut states: HashMap<String, State> = nodes
        .iter()
        .map(|node| (node.id.clone(), State::Pending))
        .collect();
    let (mut running, mut tasks) = (JoinSet::new(), HashMap::new());
    let (mut failure, mut halting, mut cancelled) = (None, false, false);
    loop {
        // Start or skip each node whose needs ended, until a halt or a stop.
        while !halting && !cancelled {
            let ready = nodes.iter().find(|node| {
                states[&node.id] == State::Pending
                    && node.links.iter().all(|need| ended(&states, need))
            });
            let Some(node) = ready else { break };
            let state = match runs(node, &states) {
                true => begin(context, node, &states, (&mut running, &mut tasks), &halted).await,
                false => {
                    context.skip(&node.id).await;
                    State::Skipped
                }
            };
            if let State::Failed(error) = &state {
                failure.get_or_insert(format!("the node {} failed: {error}", node.id));
                halting = true;
                let _ = halt.send(true);
            }
            states.insert(node.id.clone(), state);
        }
        if running.is_empty() {
            break;
        }

        // Wait for the end of a node, or for a cancel of the job.
        tokio::select! {
            ended = running.join_next() => {
                let (id, outcome) = match ended {
                    Some(Ok(ended)) => ended,
                    Some(Err(error)) => lost(context, &mut tasks, error).await,
                    None => continue,
                };
                let state = match outcome {
                    Outcome::Failed(error) => {
                        failure.get_or_insert(format!("the node {id} failed: {error}"));
                        if !routed(nodes, &id) {
                            halting = true;
                            let _ = halt.send(true);
                        }
                        State::Failed(error)
                    }
                    Outcome::Stopped => {
                        context.skip(&id).await;
                        State::Skipped
                    }
                    _ => State::Completed(Vec::new()),
                };
                states.insert(id, state);
            }
            _ = call::cancelled(&context.cancel), if !cancelled => cancelled = true,
        }
    }

    // Skip the nodes that did not start after a failure that stops the job.
    if halting {
        for node in nodes {
            if states[&node.id] == State::Pending {
                context.skip(&node.id).await;
            }
        }
    }
    match (cancelled || context.is_cancelled(), failure) {
        (true, _) => Outcome::Stopped,
        (false, Some(error)) => Outcome::Failed(error),
        (false, None) => Outcome::Completed,
    }
}

/// Fails the node of a task that ended with no outcome, for example after a panic outside the
/// calls of the hooks and of the executor. Returns the node and its outcome.
async fn lost(
    context: &JobContext,
    tasks: &mut HashMap<Id, String>,
    error: JoinError,
) -> (String, Outcome) {
    let id = tasks.remove(&error.id()).unwrap_or_default();
    let reason = match error.try_into_panic() {
        Ok(payload) => format!("the node panicked: {}", call::message(payload.as_ref())),
        Err(error) => format!("the node stopped: {error}"),
    };
    let error = context.log.hide(&reason);
    let event = Event {
        node: &id,
        error: error.clone(),
        ..Event::default()
    };
    context.send(EventKind::NodeFailed, event).await;
    (id, Outcome::Failed(error))
}

/// Starts a node: a switch and a merge end at once, and a run node starts in a task. A node with
/// an open `error` need gets `SCYLLA_ERROR`. Returns the new state of the node.
async fn begin(
    context: &JobContext,
    node: &DispatchNode,
    states: &HashMap<String, State>,
    (running, tasks): (&mut JoinSet<(String, Outcome)>, &mut HashMap<Id, String>),
    halted: &watch::Receiver<bool>,
) -> State {
    let mut node = node.clone();
    if let Some(errors) = errors(&node, states) {
        node.env.push(DispatchEnv {
            name: "SCYLLA_ERROR".to_owned(),
            value: errors,
            masked: false,
        });
    }
    match &node.step {
        Some(dispatch_node::Step::Switch(definition)) => {
            match switch::run(context, &node, definition).await {
                Ok(ports) => State::Completed(ports),
                Err(error) => State::Failed(error),
            }
        }
        Some(dispatch_node::Step::Merge(_)) => {
            switch::merge(context, &node.id).await;
            State::Completed(Vec::new())
        }
        _ => {
            let (context, halted, id) = (context.clone(), halted.clone(), node.id.clone());
            let task = running
                .spawn(async move { (node.id.clone(), node::run(&context, &node, halted).await) });
            tasks.insert(task.id(), id);
            State::Running
        }
    }
}
