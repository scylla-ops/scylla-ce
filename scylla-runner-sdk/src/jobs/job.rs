//! The life of one job: its work folder, its checkout, the hooks before it, the session of the
//! executor, its nodes, the hooks after it, its end, and the delete of its work folder.

use std::sync::{Arc, Mutex, PoisonError};

use scylla_proto::agents::v1::{Dispatch, EventKind};
use tokio::sync::watch;
use tokio::time::Instant;

use super::call::{self, Called};
use super::checkout::{self, Failure, Git};
use super::context::JobContext;
use super::dag;
use super::events::{self, Event, Outbox};
use super::output::Sink;
use crate::extend::{Context, Job, Log, Outcome};
use crate::runner::{Runner, Settings};

/// The node of the log lines of the runner itself for a job.
const RUNNER_NODE: &str = ".runner";

/// Runs a job until its end, then deletes its work folder. A failed checkout, hook or session
/// skips each node and fails the job. A cancel ends it with no more event.
pub(super) async fn run(
    dispatch: Dispatch,
    runner: Runner,
    settings: &Settings,
    git: Option<Git>,
    outbox: &Outbox,
    cancel: watch::Receiver<Option<Instant>>,
) {
    // Make the work folder, then start the job.
    let id = dispatch.job_id.map(|id| id.value).unwrap_or_default();
    let dir = settings.workspace_root.join(&id);
    if let Err(error) = tokio::fs::create_dir_all(dir.join(".scylla")).await {
        let event = Event {
            error: format!("the work folder: {error}"),
            ..Event::default()
        };
        events::send(outbox, &id, EventKind::JobFailed, event).await;
        return;
    }
    events::send(outbox, &id, EventKind::JobStarted, Event::default()).await;

    // Open the logs of the runner, with the masks of each node.
    let masks = dispatch
        .nodes
        .iter()
        .flat_map(|node| &node.env)
        .filter(|var| var.masked)
        .map(|var| var.value.clone())
        .collect();
    let sink = Sink::start(outbox.clone(), id.clone(), RUNNER_NODE.to_owned());
    let job = Job {
        id,
        pipeline: dispatch.pipeline_id.map(|id| id.value).unwrap_or_default(),
        project: dispatch.project_id.map(|id| id.value).unwrap_or_default(),
        image: dispatch.nodes.iter().find_map(|node| {
            node.container
                .as_ref()
                .map(|container| container.image.clone())
        }),
        dir,
    };
    let mut context = JobContext {
        job,
        runner,
        outbox: outbox.clone(),
        cancel,
        cleanup_limit: settings.cleanup_limit,
        log: Log::new(sink.lines(), Arc::new(Mutex::new(masks))),
        session: None,
        used_image: Arc::default(),
    };

    // Fetch the code, run the hooks before the job, open the session, and run the nodes.
    let (job, cancel) = (&context.job, context.cancel.clone());
    let fetched = match &dispatch.checkout {
        Some(spec) => checkout::run(spec, git, &job.dir, &job.id, outbox, cancel).await,
        None => Ok(()),
    };
    let prepared = match fetched {
        Ok(()) => match prepare(&mut context).await {
            Err(Some(reason)) => {
                context.log.report(&reason).await;
                Err(Some(reason))
            }
            prepared => prepared,
        },
        Err(Failure::Failed(error)) => Err(Some(format!("the checkout failed: {error}"))),
        Err(Failure::Halted) => Err(None),
    };
    let outcome = match prepared {
        Ok(()) => dag::drive(&dispatch.nodes, &context).await,
        Err(Some(error)) => {
            for node in &dispatch.nodes {
                context.skip(&node.id).await;
            }
            Outcome::Failed(error)
        }
        Err(None) => Outcome::Stopped,
    };
    close(&context).await;

    // Run the hooks after the job, then report its end, unless the server stopped it.
    let outcome = match after(&context, outcome).await {
        Outcome::Failed(reason) => Outcome::Failed(context.log.hide(&reason)),
        outcome => outcome,
    };
    sink.finish().await;
    match outcome {
        Outcome::Completed => {
            context
                .send(EventKind::JobCompleted, Event::default())
                .await
        }
        Outcome::Failed(error) => {
            let event = Event {
                error,
                ..Event::default()
            };
            context.send(EventKind::JobFailed, event).await;
        }
        _ => {}
    }
    if !settings.keep_workspace {
        remove(&context).await;
    }
}

/// Runs `before_job` of each hook in order, then opens the session. Returns the reason of a
/// failure, or `None` after a cancel. A session that opens after a cancel stays, to close it.
async fn prepare(context: &mut JobContext) -> Result<(), Option<String>> {
    let (job, cancel) = (&context.job, &context.cancel);
    let trigger = || async {
        call::cancelled(cancel).await;
    };
    for (name, hook) in context.runner.hooks() {
        let (stop, cx) = Context::new(context.log.clone());
        match call::call(|| hook.before_job(job, &cx), stop, trigger()).await {
            Called::Returned(Ok(())) => {}
            Called::Returned(Err(error)) => {
                return Err(Some(format!(
                    "the hook {name} failed before the job: {error}"
                )));
            }
            Called::Panicked(message) => {
                return Err(Some(format!(
                    "the hook {name} panicked before the job: {message}"
                )));
            }
            Called::Stopped | Called::Late(_) => return Err(None),
        }
    }
    let (stop, cx) = Context::new(context.log.clone());
    let opened = call::call(|| context.runner.executor().open(job, &cx), stop, trigger()).await;
    let session = match opened {
        Called::Returned(Ok(session)) => session,
        Called::Returned(Err(error)) => {
            return Err(Some(format!(
                "the executor did not open a session: {error}"
            )));
        }
        Called::Panicked(message) => {
            return Err(Some(format!(
                "the executor panicked at the open of a session: {message}"
            )));
        }
        Called::Late(Ok(session)) => {
            context.session = Some(Arc::from(session));
            return Err(None);
        }
        Called::Stopped | Called::Late(Err(_)) => return Err(None),
    };
    context.session = Some(Arc::from(session));
    Ok(())
}

/// Closes the session. An error goes to the logs of the runner.
async fn close(context: &JobContext) {
    let Some(session) = &context.session else {
        return;
    };
    let (stop, cx) = Context::new(context.log.clone());
    let (cancel, limit) = (&context.cancel, context.cleanup_limit);
    let reason = match call::cleanup("close", || session.close(&cx), stop, cancel, limit).await {
        Called::Returned(Err(error)) => format!("the session did not close: {error}"),
        Called::Panicked(message) => format!("the session panicked at its close: {message}"),
        _ => return,
    };
    let hidden = context.log.hide(&reason);
    tracing::warn!(job = %context.job.id, reason = %hidden, "the session of a job did not close");
    context.log.report(&reason).await;
}

/// Runs `after_job` of each hook in the reverse order. An error fails a job that completed.
async fn after(context: &JobContext, mut outcome: Outcome) -> Outcome {
    for (name, hook) in context.runner.hooks().rev() {
        let (stop, cx) = Context::new(context.log.clone());
        let make = || hook.after_job(&context.job, &outcome, &cx);
        let (cancel, limit) = (&context.cancel, context.cleanup_limit);
        let reason = match call::cleanup("after_job", make, stop, cancel, limit).await {
            Called::Returned(Err(error)) => {
                format!("the hook {name} failed after the job: {error}")
            }
            Called::Panicked(message) => {
                format!("the hook {name} panicked after the job: {message}")
            }
            _ => continue,
        };
        context.log.report(&reason).await;
        if outcome == Outcome::Completed {
            outcome = Outcome::Failed(reason);
        }
    }
    outcome
}

/// Deletes the work folder of the job with the executor, with the first image that a node used.
/// The runner drops the delete at the cleanup limit. A failure goes to the log.
async fn remove(context: &JobContext) {
    let mut job = context.job.clone();
    if job.image.is_none() {
        job.image = (context.used_image.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
    }
    let make = || context.runner.executor().remove_workspace(&job);
    let removed = call::call(make, watch::channel(false).0, std::future::pending());
    let error = match tokio::time::timeout(context.cleanup_limit, removed).await {
        Err(_) => "the delete did not end at the cleanup limit: the runner drops it".to_owned(),
        Ok(Called::Returned(Err(error))) => context.log.hide(&error.to_string()),
        Ok(Called::Panicked(message)) => context.log.hide(&message),
        Ok(_) => return,
    };
    tracing::warn!(%error, dir = %job.dir.display(), "the work folder of a job stays");
}
