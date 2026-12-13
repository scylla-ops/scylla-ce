//! The tests of the log lines of the runner itself for a job: the reserved node `.runner`.

use std::time::Duration;

use scylla_proto::agents::v1::EventKind;
use scylla_proto::pipelines::v1::JobStatus;
use scylla_testkit::{exec_node, text};
use sqlx::PgPool;

use super::runs::pipeline;
use crate::app;

/// The server stores the lines of the node `.runner` for each job, as the lines of a node of the
/// job.
#[sqlx::test(migrations = false)]
async fn append_stores_the_lines_of_the_runner(pool: PgPool) {
    // given
    let app = app(pool).await;
    let (owner, workspace, _, pipeline) = pipeline(&app, vec![exec_node("build", &[])]).await;
    let mut runner = app.runner_with(owner, workspace, &[]).await;
    let job = text(&app.run_pipeline(owner, &pipeline).await.unwrap().id).to_owned();
    runner
        .dispatch_in(Duration::from_secs(10))
        .await
        .expect("a dispatch");
    runner.event(&job, EventKind::JobStarted, "").await;

    // when
    runner.log(&job, ".runner", "the hook starts").await;
    runner
        .event(&job, EventKind::JobFailed, "the hook failed")
        .await;
    for _ in 0..50 {
        let read = app.get_job(owner, &job).await.unwrap();
        if read.status == JobStatus::Failed as i32 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let tail = app.tail_job_logs(owner, &job, ".runner", "").await.unwrap();

    // then
    let lines: Vec<_> = tail
        .iter()
        .flat_map(|batch| &batch.lines)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(lines, vec!["the hook starts"]);
}
