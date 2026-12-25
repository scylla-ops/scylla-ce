//! The tests of the order of the events of a repository: an event whose check waits for GitHub runs
//! before the next events of its repository, and it does not delay another repository.

use std::sync::Arc;

use scylla_proto::pipelines::v1::JobStatus;
use scylla_testkit::{text, wait_for_requests, FakeProvider, LinkRow, TestApp};
use serde_json::json;
use sqlx::PgPool;
use tokio::sync::Notify;

use super::{
    app_with_fake, github_pull, github_push, jobs_of, linked, pipeline_with, post_github, Linked,
    OTHER_SHA, SHA,
};

/// The route of the permission of `GITHUB_PERSON` on the linked repository.
const PERMISSION: &str = "/repos/octo/app/collaborators/octo-dev/permission";

/// Two linked repositories of one connection. The first check of `octo/app` fails, and the second
/// one waits for a signal.
struct Setup {
    /// The server.
    app: TestApp,
    /// The fake GitHub.
    fake: FakeProvider,
    /// The project of `octo/app`.
    linked: Linked,
    /// Its pipeline.
    pipeline: String,
    /// The project of `octo/web`.
    other: Linked,
    /// Its pipeline.
    other_pipeline: String,
    /// Gives the second check its answer.
    gate: Arc<Notify>,
}

/// Makes the two projects, each one with a pipeline for the pushes and the pull requests.
async fn setup(pool: PgPool) -> Setup {
    // Link the two repositories.
    let (app, fake) = app_with_fake(pool).await;
    let linked = linked(&app, "github").await;
    let project = app.create_project(linked.owner, "Web").await.unwrap();
    let other = Linked {
        owner: linked.owner,
        workspace: linked.workspace,
        connection: linked.connection.clone(),
        project: text(&project.id).to_owned(),
    };
    let link = LinkRow {
        project: &other.project,
        connection: &other.connection,
        external_id: "8",
        full_name: "octo/web",
        default_branch: "main",
    };
    app.insert_repository_link(&link).await;
    app.set_link_reports(&other.project, false).await;

    // Make the pipelines, and hold the check of the first repository.
    let rules = [("push", json!({})), ("pull_request", json!({}))];
    let (pipeline, _) = pipeline_with(&app, &linked, &rules).await;
    let (other_pipeline, _) = pipeline_with(&app, &other, &rules).await;
    fake.answer_installation_token();
    app.insert_old_grant(&fake, &linked.project, "read").await;
    let gate = fake.hold_github_permission("octo/app");
    Setup {
        app,
        fake,
        linked,
        pipeline,
        other,
        other_pipeline,
        gate,
    }
}

impl Setup {
    /// Waits until the first event of `octo/app` is at its second check.
    async fn wait_for_the_check(&self) {
        wait_for_requests(&self.fake, "GET", PERMISSION, 2).await;
    }

    /// Pushes to `octo/web`, and waits for the end of this event.
    async fn push_to_the_other(&self, key: &str) {
        let mut push = github_push("refs/heads/main", SHA, "Fix the page");
        push["repository"]["id"] = json!(8);
        push["repository"]["full_name"] = json!("octo/web");
        post_github(&self.app, "push", key, &push).await;
        let done = self.app.wait_for_delivery(key).await;
        assert_eq!(done.error, "");
    }

    /// Returns the keys of the deliveries whose work did not end.
    async fn in_work(&self) -> Vec<String> {
        let rows = self.app.deliveries().await.into_iter();
        rows.filter(|row| !row.processed)
            .map(|row| row.key)
            .collect()
    }
}

/// The check of a commit of a pull request from a fork waits for GitHub, and a new commit comes in
/// this time. The run of the new commit stays, and the run of the old commit is replaced.
#[sqlx::test(migrations = false)]
async fn a_new_commit_runs_after_the_event_that_waits(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    setup
        .fake
        .answer_pull_files("octo/app", 57, &["src/main.rs"]);
    let pull = |action: &str, sha: &str| github_pull(action, 57, sha, (99, "evil/app"), false);

    // when
    post_github(app, "pull_request", "d-1", &pull("opened", SHA)).await;
    setup.wait_for_the_check().await;
    post_github(app, "pull_request", "d-2", &pull("synchronize", OTHER_SHA)).await;
    setup.push_to_the_other("d-3").await;
    let in_work = setup.in_work().await;
    setup.gate.notify_one();
    let done = [
        app.wait_for_delivery("d-1").await.error,
        app.wait_for_delivery("d-2").await.error,
    ];

    // then
    assert_eq!(done, ["", ""]);
    let jobs = jobs_of(app, &setup.linked, &setup.pipeline).await;
    let runs = jobs
        .iter()
        .map(|job| (job.source.as_ref().unwrap().sha.as_str(), job.status()));
    let expected = [
        (OTHER_SHA, JobStatus::AwaitingApproval),
        (SHA, JobStatus::Cancelled),
    ];
    assert_eq!(runs.collect::<Vec<_>>(), expected);
    let heads = app.poll_heads(&setup.linked.project).await;
    let head = ("refs/pull/57/head".to_owned(), OTHER_SHA.to_owned());
    assert_eq!(heads, [head]);
    assert_eq!(in_work, ["d-1", "d-2"]);
}

/// The check of a push waits for GitHub, and a poll finds a newer head in this time. The newer head
/// stays the head of the branch.
#[sqlx::test(migrations = false)]
async fn a_polled_head_runs_after_the_event_that_waits(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let app = &setup.app;
    let project = &setup.linked.project;
    for name in ["branches", "pulls"] {
        app.insert_poll_state(project, name, None).await;
    }
    let heads = [("main", OTHER_SHA)];
    setup
        .fake
        .answer_github_heads("octo/app", &heads, json!([]), "\"e-1\"");
    let polled = format!("poll:octo/app:refs/heads/main:{OTHER_SHA}");

    // when
    let push = github_push("refs/heads/main", SHA, "Fix the build");
    post_github(app, "push", "d-1", &push).await;
    setup.wait_for_the_check().await;
    let since = app.poll_now(project).await;
    app.wait_for_poll(project, &since).await;
    setup.push_to_the_other("d-2").await;
    let in_work = setup.in_work().await;
    setup.gate.notify_one();
    let done = [
        app.wait_for_delivery("d-1").await.error,
        app.wait_for_delivery(&polled).await.error,
    ];

    // then
    assert_eq!(done, ["", ""]);
    let jobs = jobs_of(app, &setup.linked, &setup.pipeline).await;
    let commits = jobs
        .iter()
        .map(|job| job.source.as_ref().unwrap().sha.as_str());
    assert_eq!(commits.collect::<Vec<_>>(), [OTHER_SHA, SHA]);
    let heads = app.poll_heads(project).await;
    let head = ("refs/heads/main".to_owned(), OTHER_SHA.to_owned());
    assert_eq!(heads, [head]);
    assert_eq!(in_work, ["d-1".to_owned(), polled]);
}

/// A push waits for the event before it, and the project loses its link in this time. The push starts
/// no run.
#[sqlx::test(migrations = false)]
async fn an_event_that_waits_starts_no_run_after_the_end_of_the_link(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let (app, linked) = (&setup.app, &setup.linked);
    let push = |sha: &str| github_push("refs/heads/main", sha, "Fix the build");
    post_github(app, "push", "d-1", &push(SHA)).await;
    setup.wait_for_the_check().await;
    post_github(app, "push", "d-2", &push(OTHER_SHA)).await;
    wait_for_requests(&setup.fake, "GET", PERMISSION, 3).await;
    setup.push_to_the_other("d-3").await;

    // when
    let unlinked = app.unlink_repository(linked.owner, &linked.project).await;
    setup.gate.notify_one();
    app.wait_for_delivery("d-1").await;
    app.wait_for_delivery("d-2").await;

    // then
    unlinked.unwrap();
    let jobs = jobs_of(app, linked, &setup.pipeline).await;
    assert!(jobs.is_empty(), "{jobs:?}");
}

/// An event that waits for GitHub does not delay another repository of the same connection.
#[sqlx::test(migrations = false)]
async fn an_event_that_waits_does_not_delay_another_repository(pool: PgPool) {
    // given
    let setup = setup(pool).await;
    let push = github_push("refs/heads/main", SHA, "Fix the build");
    post_github(&setup.app, "push", "d-1", &push).await;
    setup.wait_for_the_check().await;

    // when
    setup.push_to_the_other("d-2").await;

    // then
    let jobs = jobs_of(&setup.app, &setup.other, &setup.other_pipeline).await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(setup.in_work().await, ["d-1"]);
    let waiting = jobs_of(&setup.app, &setup.linked, &setup.pipeline).await;
    assert!(waiting.is_empty(), "{waiting:?}");
}
