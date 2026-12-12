//! The jobs on the stream of a runner: the placement of the pending jobs with their checkout, the
//! events and the logs of the runner, and the messages of the server.

use scylla_domain::authz::Object;
use scylla_domain::identity::runners::{
    CURRENT_RUNNER_PROTOCOL, MIN_RUNNER_PROTOCOL, SAMPLE_INTERVAL,
};
use scylla_domain::projects::jobs::{JobEvent, JobId, LogLine, LogStream, RunScope};
use scylla_domain::projects::pipelines::{NodeId, PipelineAccess, PipelineHolder, PortName};
use scylla_domain::tenancy::workspaces::WorkspaceId;
use scylla_extension::{AccessError, Gate, Principal};
use scylla_proto::agents::v1 as pb;
use scylla_proto::agents::v1::open_stream_response::Message as Down;
use scylla_proto::apps::v1 as apps_pb;
use scylla_proto::pipelines::v1 as pipelines_pb;
use time::OffsetDateTime;
use tonic::Status;

use super::dispatch::dispatch;
use super::registry::Features;
use super::stream::{Outbox, Stream};
use crate::api::parse::{self, ToProto};
use crate::features::integrations::checkout;
use crate::features::projects::jobs::runs::{self, Reply};

/// Sends one message to the runner. Returns `false` when the runner is gone.
pub(super) async fn send(out: &Outbox, message: Down) -> bool {
    let message = pb::OpenStreamResponse {
        message: Some(message),
    };
    out.send(Ok(message)).await.is_ok()
}

/// Makes the answer to the hello, with the runner protocols that the server takes and the time
/// between two samples of the machine.
pub(super) fn welcome(expires_at: OffsetDateTime) -> Down {
    Down::Welcome(pb::Welcome {
        expires_at: Some(parse::timestamp(expires_at)),
        agent_protocol: Some(protocol_range()),
        metrics_interval_seconds: SAMPLE_INTERVAL.whole_seconds().try_into().unwrap_or(0),
    })
}

/// Returns the runner protocols that the server takes.
fn protocol_range() -> apps_pb::AgentProtocolRange {
    apps_pb::AgentProtocolRange {
        min: MIN_RUNNER_PROTOCOL,
        current: CURRENT_RUNNER_PROTOCOL,
    }
}

/// Makes the answer to a renewal.
pub(super) fn renewed(expires_at: OffsetDateTime) -> Down {
    Down::Renewed(pb::Renewed {
        expires_at: Some(parse::timestamp(expires_at)),
    })
}

/// Makes the command that stops a job.
pub(super) fn cancel(job: JobId) -> Down {
    Down::Cancel(pb::Cancel {
        job_id: Some(job.to_proto()),
    })
}

/// Returns the jobs that the runner may take: each project of its workspace with the role
/// `runner` of the workspace, else the projects where it has the role `runner`. It is not a
/// route check.
pub(super) async fn run_scope(
    gate: &dyn Gate,
    principal: &Principal,
    workspace: WorkspaceId,
) -> Result<RunScope, AccessError> {
    let name = PipelineHolder::RUN_JOBS.name();
    let answers = gate
        .permissions(principal, &Object::of(workspace), Some(workspace), &[name])
        .await?;
    if answers.first().copied().unwrap_or(false) {
        return Ok(RunScope::Workspace);
    }
    let projects = gate.granted(principal, PipelineAccess::RUN_JOBS).await?;
    Ok(match projects.is_empty() {
        true => RunScope::Nothing,
        false => RunScope::Projects(projects),
    })
}

/// Checks the jobs of the runner after its hello, and returns the jobs that it must stop.
pub(super) async fn reconcile(stream: &Stream, running: &[JobId]) -> Result<Vec<JobId>, Status> {
    let (stop, released) = runs::reconcile(&stream.pool, stream.app, running).await?;
    if released {
        stream.registry.wake_all();
    }
    Ok(stop)
}

/// Gives pending jobs to a runner with the role, while it holds fewer jobs than its capacity. A
/// job with a checkout gets a short-lived token first, and a job with no token fails with the
/// reason. Returns `false` when the runner is gone.
pub(super) async fn fill(stream: &Stream, out: &Outbox) -> Result<bool, Status> {
    // Find the jobs that the runner may take.
    let Some(workspace) = stream.workspace else {
        return Ok(true);
    };
    let projects = match &stream.scope {
        RunScope::Nothing => return Ok(true),
        RunScope::Workspace => None,
        RunScope::Projects(projects) => Some(projects.as_slice()),
    };
    let sealer = stream.sealer.as_deref();

    // Give a job with its secrets and its checkout while the runner has room.
    while runs::held(&stream.pool, stream.app).await? < stream.capacity {
        let features = Features {
            containers: stream.containers,
            checkout: stream.checkout,
            conditions: stream.conditions,
        };
        let claimed = runs::claim(
            &stream.pool,
            sealer,
            workspace,
            projects,
            stream.app,
            features,
            &stream.labels,
        );
        let Some(assignment) = claimed.await? else {
            break;
        };
        let checkout = match checkout::prepare(&stream.vcs, &assignment.job).await {
            Ok(checkout) => checkout,
            Err(reason) => {
                runs::fail(&stream.pool, assignment.job.id, &reason).await?;
                continue;
            }
        };
        tracing::info!(event = "job.dispatched", job = %assignment.job.id, app = %stream.app);
        if !send(out, dispatch(assignment, checkout)).await {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Applies an event of the runner. A job that the runner must not run gets a cancel, and the end
/// of a job gives room for another job.
pub(super) async fn event(
    stream: &Stream,
    event: pb::JobEvent,
    out: &Outbox,
) -> Result<bool, Status> {
    let job: JobId = parse::required(event.job_id.clone(), "event.job_id")?;
    let domain = event_of(event)?;
    match runs::apply(&stream.pool, stream.app, job, &domain).await? {
        Reply::Nothing => Ok(true),
        Reply::Cancel => Ok(send(out, cancel(job)).await),
        Reply::Ended => {
            stream.registry.wake_all();
            fill(stream, out).await
        }
    }
}

/// Stores a batch of lines of a node or of the checkout. A job that the runner must not run gets a
/// cancel.
pub(super) async fn logs(
    stream: &Stream,
    batch: pb::LogBatch,
    out: &Outbox,
) -> Result<bool, Status> {
    // Read the batch: at most 1000 lines, each cut at 64 KiB.
    let job: JobId = parse::required(batch.job_id, "logs.job_id")?;
    if batch.lines.is_empty() || batch.lines.len() > LogLine::MAX_BATCH {
        return Err(Status::invalid_argument(
            "logs.lines must have 1 to 1000 lines",
        ));
    }
    let now = OffsetDateTime::now_utc();
    let lines: Vec<LogLine> = batch
        .lines
        .into_iter()
        .map(|line| LogLine {
            stream: match line.stream() {
                pipelines_pb::LogStream::Stderr => LogStream::Stderr,
                _ => LogStream::Stdout,
            },
            text: LogLine::cut(line.text),
            at: line
                .at
                .and_then(|at| {
                    let nanos = i128::from(at.seconds) * 1_000_000_000 + i128::from(at.nanos);
                    OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()
                })
                .unwrap_or(now),
        })
        .collect();

    // Store it.
    match runs::append(&stream.pool, stream.app, job, &batch.node_id, &lines).await? {
        Reply::Cancel => Ok(send(out, cancel(job)).await),
        Reply::Nothing | Reply::Ended => Ok(true),
    }
}

/// Reads an event of the runner.
fn event_of(event: pb::JobEvent) -> Result<JobEvent, Status> {
    let node = || {
        NodeId::parse(event.node_id.clone())
            .map_err(|error| Status::invalid_argument(format!("event.node_id {error}")))
    };
    Ok(match event.kind() {
        pb::EventKind::JobStarted => JobEvent::JobStarted,
        pb::EventKind::NodeStarted => JobEvent::NodeStarted(node()?),
        pb::EventKind::NodeRetrying => JobEvent::NodeRetrying {
            node: node()?,
            attempt: event.attempt,
        },
        pb::EventKind::NodeCompleted => JobEvent::NodeCompleted {
            node: node()?,
            exit_code: event.exit_code,
            ports: event
                .ports
                .iter()
                .map(|port| PortName::parse(port.clone()))
                .collect::<Result<_, _>>()
                .map_err(|error| Status::invalid_argument(format!("event.ports {error}")))?,
        },
        pb::EventKind::NodeFailed => JobEvent::NodeFailed {
            node: node()?,
            exit_code: event.exit_code,
            error: event.error.clone(),
        },
        pb::EventKind::NodeSkipped => JobEvent::NodeSkipped(node()?),
        pb::EventKind::JobCompleted => JobEvent::JobCompleted,
        pb::EventKind::JobFailed => JobEvent::JobFailed(event.error.clone()),
        pb::EventKind::CheckoutStarted => JobEvent::CheckoutStarted,
        pb::EventKind::CheckoutCompleted => JobEvent::CheckoutCompleted,
        pb::EventKind::CheckoutFailed => JobEvent::CheckoutFailed(event.error.clone()),
        pb::EventKind::Unspecified => {
            return Err(Status::invalid_argument("event.kind is required"));
        }
    })
}
