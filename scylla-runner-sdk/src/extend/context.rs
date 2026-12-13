//! What each call of a hook or of an executor gets: a writer of log lines and a stop signal.

use std::sync::{Arc, Mutex, PoisonError};

use scylla_proto::pipelines::v1::{LogLine, LogStream};
use tokio::sync::{mpsc, watch};

use super::types::EnvVar;
use crate::jobs::output;

/// What a call of a hook or of an executor gets.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Context {
    /// The writer of the lines of the call: the logs of the node for a node hook and for an
    /// attempt, the logs of the node `.runner` for a job hook and for the open and the close of
    /// a session.
    pub log: Log,
    /// The signal that asks the call to stop.
    pub stop: Stop,
}

impl Context {
    /// Makes a context with a new stop signal, and returns the sender of the signal.
    pub(crate) fn new(log: Log) -> (watch::Sender<bool>, Self) {
        let (stop, stopped) = watch::channel(false);
        (
            stop,
            Self {
                log,
                stop: Stop::new(stopped),
            },
        )
    }
}

/// The writer of the log lines of a node. Each line passes the masks of the node, and a line
/// longer than 64 KiB is cut.
#[derive(Clone, Debug)]
pub struct Log {
    /// The lines to batch.
    lines: mpsc::Sender<LogLine>,
    /// The values that the lines mask.
    masks: Arc<Mutex<Vec<String>>>,
}

impl Log {
    /// Makes a writer of lines to a batcher, with shared masks.
    pub(crate) fn new(lines: mpsc::Sender<LogLine>, masks: Arc<Mutex<Vec<String>>>) -> Self {
        Self { lines, masks }
    }

    /// Writes lines to the standard output of the node. Each `\n` starts a new line.
    pub async fn stdout(&self, text: &str) {
        self.write(LogStream::Stdout, text).await;
    }

    /// Writes lines to the standard error of the node. Each `\n` starts a new line.
    pub async fn stderr(&self, text: &str) {
        self.write(LogStream::Stderr, text).await;
    }

    /// Writes masked lines to a stream.
    pub(crate) async fn write(&self, stream: LogStream, text: &str) {
        for text in self.hide(text).split('\n') {
            let _ = self.lines.send(output::line(stream, text.to_owned())).await;
        }
    }

    /// Returns a text with each mask of the log hidden.
    pub(crate) fn hide(&self, text: &str) -> String {
        let masks = self.masks.lock().unwrap_or_else(PoisonError::into_inner);
        output::mask(text.to_owned(), &masks)
    }

    /// Writes a line of the runner itself to the standard error.
    pub(crate) async fn report(&self, text: &str) {
        let text = format!("{}{text}", output::REPORT);
        self.write(LogStream::Stderr, &text).await;
    }

    /// Adds the values of the masked variables to the masks.
    pub(crate) fn mask(&self, vars: &[EnvVar]) {
        let mut masks = self.masks.lock().unwrap_or_else(PoisonError::into_inner);
        for var in vars.iter().filter(|var| var.masked) {
            if !masks.contains(&var.value) {
                masks.push(var.value.clone());
            }
        }
    }
}

/// The signal that asks a call to stop: after a timeout, the failure of another node, a cancel or
/// a stop of the runner. After the signal, a call has 5 seconds to return, then the runner drops
/// it. A cleanup call has the cleanup limit of the job.
#[derive(Clone, Debug)]
pub struct Stop(watch::Receiver<bool>);

impl Stop {
    /// Makes a stop signal from a flag.
    pub(crate) fn new(flag: watch::Receiver<bool>) -> Self {
        Self(flag)
    }

    /// Returns `true` after the signal.
    pub fn is_stopped(&self) -> bool {
        *self.0.borrow()
    }

    /// Waits for the signal.
    pub async fn wait(&self) {
        let mut stopped = self.0.clone();
        if stopped.wait_for(|stopped| *stopped).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

#[cfg(test)]
mod tests {
    //! Unit tests of the masks of the log lines.

    use std::sync::{Arc, Mutex};

    use tokio::sync::mpsc;

    use super::Log;

    /// A masked value of two lines does not show in a line of a report.
    #[tokio::test]
    async fn a_mask_of_two_lines_hides_each_line() {
        // given
        let (lines, mut written) = mpsc::channel(8);
        let key = "-----BEGIN KEY-----\nc2VjcmV0LWtleQ==".to_owned();
        let log = Log::new(lines, Arc::new(Mutex::new(vec![key])));

        // when
        log.report("the vault refused -----BEGIN KEY-----\nc2VjcmV0LWtleQ== today")
            .await;
        drop(log);
        let mut texts = Vec::new();
        while let Some(line) = written.recv().await {
            texts.push(line.text);
        }

        // then
        assert_eq!(texts.len(), 1, "{texts:?}");
        assert!(
            texts[0].ends_with("the vault refused *** today"),
            "{texts:?}"
        );
    }
}
