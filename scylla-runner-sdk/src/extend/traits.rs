//! The extension points of the runner: the hooks around a job and its nodes, and the executor that
//! runs the attempts of the nodes.

use std::future::Future;
use std::pin::Pin;

use super::context::Context;
use super::types::{Attempt, Exit, Job, Node, Outcome};

/// A future in a box, the result of each method of a hook and of an executor.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The error of a hook or of an executor.
pub type Error = Box<dyn std::error::Error + Send + Sync>;

/// Code that runs around a job and around each run node of the job. Each method has a default
/// body that does nothing. The before-calls run in the order of the registration, and the
/// after-calls in the reverse order.
pub trait Hook: Send + Sync {
    /// The name of the hook in the reason of a failure. The default is the name of the type.
    fn name(&self) -> &str {
        std::any::type_name::<Self>()
    }

    /// Runs after the checkout, before the session of the job opens. An error fails the job, and
    /// each node is skipped.
    fn before_job<'a>(
        &'a self,
        _job: &'a Job,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    /// Runs one time for each job that started, after the session closed, on each path. An
    /// error fails a job that completed. It cannot complete a job that failed.
    fn after_job<'a>(
        &'a self,
        _job: &'a Job,
        _outcome: &'a Outcome,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    /// Runs one time before the first attempt of a run node. It can change the step, the
    /// variables, the work folder, the image and the timeout. An error fails the node with no
    /// attempt.
    fn before_node<'a>(
        &'a self,
        _job: &'a Job,
        _node: &'a mut Node,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    /// Runs one time for each run node that started, after its last attempt. It can change the
    /// outcome in the two directions. An error fails the node. A stopped node stays stopped.
    fn after_node<'a>(
        &'a self,
        _job: &'a Job,
        _node: &'a Node,
        _outcome: &'a mut Outcome,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }
}

/// Runs the attempts of the run nodes, on this machine or on another platform.
pub trait Executor: Send + Sync {
    /// The container runtime, for example `docker`, or `None` if the executor runs no image. The
    /// server gives a job with a container only to a runner with a container runtime.
    fn container_runtime(&self) -> Option<&str> {
        None
    }

    /// Opens the session of a job, before its first node. An error fails the job, and each node
    /// is skipped.
    fn open<'a>(
        &'a self,
        job: &'a Job,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>>;

    /// Deletes the work folder of a job after its end, unless the runner keeps it. The default
    /// deletes the folder.
    fn remove_workspace<'a>(&'a self, job: &'a Job) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { Ok(tokio::fs::remove_dir_all(&job.dir).await?) })
    }
}

/// The session of one job. The nodes of a job run at the same time, so the methods take `&self`.
pub trait Session: Send + Sync {
    /// Runs one attempt of a node, writes its lines, and returns its exit. An error is a failed
    /// attempt. After the attempt, the output file of the node is in `.scylla/out/<node>` of the
    /// local work folder.
    fn run<'a>(
        &'a self,
        attempt: &'a Attempt,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Exit, Error>>;

    /// Closes the session after the last node. An error goes to the logs. The default does
    /// nothing.
    fn close<'a>(&'a self, _cx: &'a Context) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }
}
