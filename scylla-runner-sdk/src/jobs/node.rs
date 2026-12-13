//! The life of a run node: its start, the hooks before it, its attempts through the session, the
//! hooks after it, and its end.

mod public;

use std::sync::{Arc, Mutex, PoisonError};

use scylla_proto::agents::v1::{DispatchNode, EventKind};
use tokio::sync::watch;

use self::public::{inside, public};
use super::call::{self, Called};
use super::context::JobContext;
use super::events::Event;
use super::output::Sink;
use crate::extend::{Attempt, Context, EnvVar, Log, Node, Outcome, Stop};

/// Runs a node: its start, the hooks before it, its attempts, the hooks after it, then its end.
/// The last event goes after the hooks. A halt or a cancel gives `Stopped` and no last event.
pub(super) async fn run(
    context: &JobContext,
    dispatch: &DispatchNode,
    halted: watch::Receiver<bool>,
) -> Outcome {
    // Tell the start, and open the logs of the node.
    let event = Event {
        node: &dispatch.id,
        attempt: 1,
        ..Event::default()
    };
    context.send(EventKind::NodeStarted, event).await;
    let mut node = public(dispatch);
    let sink = Sink::start(
        context.outbox.clone(),
        context.job.id.clone(),
        node.id.clone(),
    );
    let log = Log::new(sink.lines(), Arc::new(Mutex::new(Vec::new())));
    log.mask(&node.env);

    // Run the hooks before the node, then its attempts, then the hooks after it.
    let (mut outcome, exit_code) = match before(context, &mut node, &log, &halted).await {
        Ok(()) => {
            if let Some(image) = &node.image {
                let mut used = (context.used_image.lock()).unwrap_or_else(PoisonError::into_inner);
                used.get_or_insert_with(|| image.clone());
            }
            attempts(context, &node, dispatch.retries, &log, &halted).await
        }
        Err(outcome) => (outcome, None),
    };
    after(context, &node, &mut outcome, &log).await;
    if let Outcome::Failed(reason) = &outcome {
        outcome = Outcome::Failed(log.hide(reason));
    }

    // Send the last lines, then the end.
    sink.finish().await;
    let event = Event {
        node: &node.id,
        exit_code,
        ..Event::default()
    };
    match &outcome {
        Outcome::Completed => context.send(EventKind::NodeCompleted, event).await,
        Outcome::Failed(error) => {
            let error = error.clone();
            context
                .send(EventKind::NodeFailed, Event { error, ..event })
                .await;
        }
        _ => {}
    }
    outcome
}

/// Runs `before_node` of each hook in order, until an error. Then checks the work folder.
async fn before(
    context: &JobContext,
    node: &mut Node,
    log: &Log,
    halted: &watch::Receiver<bool>,
) -> Result<(), Outcome> {
    for (name, hook) in context.runner.hooks() {
        let (stop, cx) = Context::new(log.clone());
        let trigger = halt(context, halted);
        let called = call::call(|| hook.before_node(&context.job, node, &cx), stop, trigger).await;
        log.mask(&node.env);
        context.log.mask(&node.env);
        let reason = match called {
            Called::Returned(Ok(())) => continue,
            Called::Returned(Err(error)) => {
                format!("the hook {name} failed before the node: {error}")
            }
            Called::Panicked(message) => {
                format!("the hook {name} panicked before the node: {message}")
            }
            Called::Stopped | Called::Late(_) => return Err(Outcome::Stopped),
        };
        log.report(&reason).await;
        return Err(Outcome::Failed(reason));
    }
    let Some(inside) = inside(&node.working_dir) else {
        let reason = format!(
            "the work folder {} is outside the folder of the job",
            node.working_dir.display()
        );
        log.report(&reason).await;
        return Err(Outcome::Failed(reason));
    };
    node.working_dir = inside;
    Ok(())
}

/// Runs the attempts of a node through the session, until a success, a stop, or the last
/// failure. Returns the outcome and the last exit code.
async fn attempts(
    context: &JobContext,
    node: &Node,
    retries: u32,
    log: &Log,
    halted: &watch::Receiver<bool>,
) -> (Outcome, Option<i32>) {
    let Some(session) = &context.session else {
        return (Outcome::Failed("no session".to_owned()), None);
    };
    let job = &context.job;
    for number in 1..=retries + 1 {
        // Tell a retry, then run the attempt until its end, its timeout, or a stop.
        if number > 1 {
            let event = Event {
                node: &node.id,
                attempt: number,
                ..Event::default()
            };
            context.send(EventKind::NodeRetrying, event).await;
        }
        let attempt = attempt(context, node, number);
        let (stop, cx) = Context::new(log.clone());
        let trigger = async {
            tokio::select! {
                () = halt(context, halted) => {}
                () = tokio::time::sleep(node.timeout) => {}
            }
        };
        let (code, error) = match call::call(|| session.run(&attempt, &cx), stop, trigger).await {
            Called::Returned(Ok(exit)) if exit.code() == Some(0) => {
                return (Outcome::Completed, Some(0));
            }
            Called::Returned(Ok(exit)) => {
                let code = exit
                    .code()
                    .map_or("none".to_owned(), |code| code.to_string());
                (exit.code(), format!("exit code {code}"))
            }
            Called::Returned(Err(error)) => (None, error.to_string()),
            Called::Panicked(message) => (None, format!("the executor panicked: {message}")),
            Called::Stopped | Called::Late(_) if context.is_cancelled() || *halted.borrow() => {
                return (Outcome::Stopped, None);
            }
            Called::Stopped | Called::Late(_) => {
                let limit = node.timeout.as_secs();
                (None, format!("the attempt ran more than {limit} seconds"))
            }
        };

        // Tell the failure, and stop at the last one.
        let hidden = log.hide(&error);
        tracing::warn!(job = %job.id, node = %node.id, attempt = number, error = %hidden, "a node attempt failed");
        log.report(&format!("attempt {number} failed: {error}"))
            .await;
        if number == retries + 1 {
            return (Outcome::Failed(error), code);
        }
    }
    (Outcome::Failed("no attempt".to_owned()), None)
}

/// Runs `after_node` of each hook in the reverse order. A hook can change the outcome between
/// completed and failed, and an error fails the node. A stopped node stays stopped.
async fn after(context: &JobContext, node: &Node, outcome: &mut Outcome, log: &Log) {
    let stopped = *outcome == Outcome::Stopped;
    for (name, hook) in context.runner.hooks().rev() {
        let (stop, cx) = Context::new(log.clone());
        let mut changed = outcome.clone();
        let (job, cancel, limit) = (&context.job, &context.cancel, context.cleanup_limit);
        let called = call::cleanup(
            "after_node",
            || hook.after_node(job, node, &mut changed, &cx),
            stop,
            cancel,
            limit,
        )
        .await;
        let reason = match called {
            Called::Returned(Ok(())) if stopped => continue,
            Called::Returned(Ok(())) if changed == Outcome::Stopped => {
                format!("the hook {name} stopped a node that was not stopped")
            }
            Called::Returned(Ok(())) => {
                *outcome = changed;
                continue;
            }
            Called::Returned(Err(error)) => {
                format!("the hook {name} failed after the node: {error}")
            }
            Called::Panicked(message) => {
                format!("the hook {name} panicked after the node: {message}")
            }
            Called::Stopped | Called::Late(_) => continue,
        };
        log.report(&reason).await;
        if !stopped {
            *outcome = Outcome::Failed(reason);
        }
    }
}

/// Waits for a halt of the node or a cancel of the job.
async fn halt(context: &JobContext, halted: &watch::Receiver<bool>) {
    let halted = Stop::new(halted.clone());
    tokio::select! {
        _ = call::cancelled(&context.cancel) => {}
        () = halted.wait() => {}
    }
}

/// Makes an attempt of a node: its unique name, the base variables, then the variables of the
/// node.
fn attempt(context: &JobContext, node: &Node, number: u32) -> Attempt {
    let job = &context.job;
    let mut env = vec![EnvVar::new("CI", "true", false)];
    env.extend(
        job.base(&node.id)
            .map(|(name, value)| EnvVar::new(name, value, false)),
    );
    env.extend(node.env.iter().cloned());
    Attempt {
        node: node.clone(),
        number,
        name: format!("scylla-{}-{}-{number}", job.id, node.id),
        env,
    }
}
