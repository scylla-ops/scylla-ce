//! The output of a node: each line, with the values of the secrets masked, goes to the server in
//! batches.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use prost_types::Timestamp;
use scylla_proto::pipelines::v1::{LogLine, LogStream};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::events::{self, Outbox};
use crate::extend::Log;

/// The most lines in one batch.
const BATCH: usize = 500;

/// The longest wait before a batch goes.
const FLUSH: Duration = Duration::from_millis(200);

/// The longest line, in bytes.
const MAX_LINE: usize = 64 << 10;

/// The start of a line of the runner itself.
pub(crate) const REPORT: &str = "scylla-runner: ";

/// The shortest value that the runner masks.
const MIN_MASK: usize = 4;

/// The batches of the lines of one node.
pub(crate) struct Sink {
    /// The lines to batch.
    lines: mpsc::Sender<LogLine>,
    /// Tells the task to send the last batch.
    done: oneshot::Sender<()>,
    /// The task that sends the batches.
    task: JoinHandle<()>,
}

impl Sink {
    /// Starts the task that batches the lines of a node of a job.
    pub(crate) fn start(outbox: Outbox, job: String, node: String) -> Self {
        let (lines, mut input) = mpsc::channel::<LogLine>(BATCH * 2);
        let (done, mut finished) = oneshot::channel();
        let task = tokio::spawn(async move {
            let mut batch = Vec::new();
            loop {
                // Add the lines until the batch is full, the wait ends, or the sink finishes.
                let wait = (!batch.is_empty()).then_some(FLUSH);
                tokio::select! {
                    line = input.recv() => {
                        let Some(line) = line else { break };
                        batch.push(line);
                    }
                    () = flush(wait) => {
                        events::logs(&outbox, &job, &node, std::mem::take(&mut batch)).await;
                    }
                    _ = &mut finished => {
                        while let Ok(line) = input.try_recv() {
                            batch.push(line);
                            if batch.len() >= BATCH {
                                events::logs(&outbox, &job, &node, std::mem::take(&mut batch)).await;
                            }
                        }
                        break;
                    }
                }
                if batch.len() >= BATCH {
                    events::logs(&outbox, &job, &node, std::mem::take(&mut batch)).await;
                }
            }

            // Send the last lines.
            if !batch.is_empty() {
                events::logs(&outbox, &job, &node, batch).await;
            }
        });
        Self { lines, done, task }
    }

    /// Returns a sender of lines.
    pub(crate) fn lines(&self) -> mpsc::Sender<LogLine> {
        self.lines.clone()
    }

    /// Sends the lines that wait, and ends the task. A line that comes later is lost.
    pub(crate) async fn finish(self) {
        drop(self.lines);
        let _ = self.done.send(());
        let _ = self.task.await;
    }
}

/// Waits for the end of the wait of a batch, or for ever with no batch.
async fn flush(wait: Option<Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}

/// Sends a line of the runner itself in the logs of a node, because a process that does not start
/// writes nothing.
pub(super) async fn report(outbox: &Outbox, job: &str, node: &str, text: &str) {
    let line = line(LogStream::Stderr, format!("{REPORT}{text}"));
    events::logs(outbox, job, node, vec![line]).await;
}

/// Makes a line of now, cut at 64 KiB.
pub(crate) fn line(stream: LogStream, text: String) -> LogLine {
    LogLine {
        stream: stream.into(),
        text: cut(text),
        at: Some(now()),
    }
}

/// Reads the lines of a pipe until its end, and writes them to a log.
pub(super) fn read<R>(pipe: R, stream: LogStream, log: Log) -> JoinHandle<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(pipe).lines();
        while let Ok(Some(text)) = lines.next_line().await {
            log.write(stream, &text).await;
        }
    })
}

/// Replaces each value of a secret of 4 characters or more with `***`.
pub(crate) fn mask(mut text: String, masks: &[String]) -> String {
    for value in masks.iter().filter(|value| value.len() >= MIN_MASK) {
        if text.contains(value.as_str()) {
            text = text.replace(value.as_str(), "***");
        }
    }
    text
}

/// Cuts a line at 64 KiB, on a character boundary.
fn cut(mut text: String) -> String {
    if text.len() > MAX_LINE {
        let mut end = MAX_LINE;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// Returns the time now.
fn now() -> Timestamp {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Timestamp {
        seconds: since.as_secs() as i64,
        nanos: since.subsec_nanos() as i32,
    }
}

#[cfg(test)]
mod tests {
    //! Unit tests of the masks of the lines.

    use super::mask;

    /// A secret goes, and a short value stays.
    #[test]
    fn a_secret_is_masked() {
        // given
        let masks = vec!["s3cr3t".to_owned(), "ab".to_owned()];

        // when
        let line = mask("token s3cr3t and ab".to_owned(), &masks);

        // then
        assert_eq!(line, "token *** and ab");
    }
}
