//! The tests of the access of a person at a push and at a tag: a repository whose person lost the
//! access starts no run, and a check that GitHub did not answer runs again after a wait.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use scylla_core::api::ServeOptions;
use scylla_testkit::{FakeProvider, TestApp, GITHUB_PERSON};
use serde_json::json;
use sqlx::PgPool;

use super::{
    app_with_fake, deliver_github, github_push, jobs_of, linked, pipeline_with, post_github, SHA,
};

/// The route of the permission of `GITHUB_PERSON` on the linked repository.
const PERMISSION: &str = "/repos/octo/app/collaborators/octo-dev/permission";

/// A push of a repository starts no run in the project of a connection whose person lost the access,
/// and its link stops. The project of another connection to the same repository gets its run.
#[sqlx::test(migrations = false)]
async fn a_push_starts_no_run_after_the_loss_of_the_access(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let (first, second) = (linked(&app, "github").await, linked(&app, "github").await);
    let rules = [("push", json!({ "branches": ["main"] }))];
    let (stopped, _) = pipeline_with(&app, &first, &rules).await;
    let (served, _) = pipeline_with(&app, &second, &rules).await;
    fake.answer_github_refs(42, "octo/app", &[], &[]);
    app.insert_old_grant(&fake, &first.project, "none").await;

    // when
    let push = github_push("refs/heads/main", SHA, "Fix the build");
    let done = deliver_github(&app, "push", "d-1", &push).await;

    // then
    assert!(
        done.error.contains("cannot see this repository"),
        "{done:?}"
    );
    assert!(jobs_of(&app, &first, &stopped).await.is_empty());
    assert_eq!(jobs_of(&app, &second, &served).await.len(), 1);
    let link = app.link_mode(&first.project).await;
    assert_eq!(link.reason, "REPOSITORY_NOT_VISIBLE");
    assert_eq!(app.link_mode(&second.project).await.state, "active");
}

/// A push that a longer failure of GitHub refused does not keep its head, so a later poll finds it and
/// starts the run.
#[sqlx::test(migrations = false)]
async fn a_poll_finds_the_push_of_a_failed_check(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let linked = linked(&app, "github").await;
    let rules = [("push", json!({ "branches": ["main"] }))];
    let (pipeline, _) = pipeline_with(&app, &linked, &rules).await;
    for name in ["branches", "pulls"] {
        app.insert_poll_state(&linked.project, name, None).await;
    }
    fake.answer_github_heads("octo/app", &[("main", SHA)], json!([]), "\"e-1\"");
    app.insert_old_grant(&fake, &linked.project, "read").await;
    fake.refuse_github_permission("octo/app", GITHUB_PERSON.1, 502);

    // when
    let push = github_push("refs/heads/main", SHA, "Fix the build");
    let failed = deliver_github(&app, "push", "d-1", &push).await;
    let before = jobs_of(&app, &linked, &pipeline).await;
    fake.replace_github_permission("octo/app", GITHUB_PERSON, "read");
    app.poll_now(&linked.project).await;
    let key = format!("poll:octo/app:refs/heads/main:{SHA}");
    let found = app.wait_for_delivery(&key).await;

    // then
    assert!(failed.error.contains("GitHub"), "{failed:?}");
    assert!(before.is_empty(), "{before:?}");
    assert_eq!(found.error, "");
    assert_eq!(jobs_of(&app, &linked, &pipeline).await.len(), 1);
}

/// A failure of GitHub at a tag does not lose the tag: the check runs again after a wait, and the
/// tag starts its run one time.
#[sqlx::test(migrations = false)]
async fn a_tag_starts_its_run_after_a_failed_check(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let linked = linked(&app, "github").await;
    let rules = [("tag", json!({ "patterns": ["v*"] }))];
    let (pipeline, _) = pipeline_with(&app, &linked, &rules).await;
    fake.answer_github_refs(42, "octo/app", &[], &[]);
    app.insert_old_grant(&fake, &linked.project, "read").await;
    fake.refuse_github_permission_once("octo/app", 502);

    // when
    let tag = github_push("refs/tags/v1.0.0", SHA, "Release");
    let done = deliver_github(&app, "push", "d-1", &tag).await;

    // then
    assert_eq!(done.error, "");
    assert_eq!(jobs_of(&app, &linked, &pipeline).await.len(), 1);
    assert_eq!(fake.requests_to("GET", PERMISSION).len(), 2);
}

/// The check does not run again before the end of a limit of GitHub, and it stops for a limit that is
/// longer than its waits.
#[sqlx::test(migrations = false)]
async fn a_long_limit_ends_the_check_of_a_tag(pool: PgPool) {
    // given
    let (app, fake) = app_with_fake(pool).await;
    let linked = linked(&app, "github").await;
    let rules = [("tag", json!({ "patterns": ["v*"] }))];
    let (pipeline, _) = pipeline_with(&app, &linked, &rules).await;
    fake.answer_github_refs(42, "octo/app", &[], &[]);
    app.insert_old_grant(&fake, &linked.project, "read").await;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    fake.limit_github_permission("octo/app", now.as_secs() + 3600);

    // when
    let tag = github_push("refs/tags/v1.0.0", SHA, "Release");
    let done = deliver_github(&app, "push", "d-1", &tag).await;

    // then
    assert!(done.error.contains("limits the calls"), "{done:?}");
    assert!(jobs_of(&app, &linked, &pipeline).await.is_empty());
    assert_eq!(fake.requests_to("GET", PERMISSION).len(), 1);
    assert_eq!(app.link_mode(&linked.project).await.state, "active");
}

/// A connection that waits for GitHub does not delay the event of the link of another connection.
#[sqlx::test(migrations = false)]
async fn a_failed_check_does_not_delay_the_other_links(pool: PgPool) {
    // given
    let fake = FakeProvider::start().await;
    let mut vcs = fake.options(true);
    vcs.event_waits = vec![Duration::from_secs(8)];
    let options = ServeOptions {
        vcs,
        ..ServeOptions::default()
    };
    let app = TestApp::spawn_with(pool, scylla_ce::edition(), options).await;
    let (first, second) = (linked(&app, "github").await, linked(&app, "github").await);
    let rules = [("tag", json!({ "patterns": ["v*"] }))];
    let (waiting, _) = pipeline_with(&app, &first, &rules).await;
    let (served, _) = pipeline_with(&app, &second, &rules).await;
    fake.answer_github_refs(42, "octo/app", &[], &[]);
    app.insert_old_grant(&fake, &first.project, "read").await;
    fake.refuse_github_permission("octo/app", GITHUB_PERSON.1, 502);

    // when
    let tag = github_push("refs/tags/v1.0.0", SHA, "Release");
    post_github(&app, "push", "d-1", &tag).await;
    let started = async {
        while jobs_of(&app, &second, &served).await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let started = tokio::time::timeout(Duration::from_secs(5), started).await;

    // then
    assert!(started.is_ok(), "the other link waits");
    let deliveries = app.deliveries().await;
    assert!(!deliveries[0].processed, "{deliveries:?}");
    assert!(jobs_of(&app, &first, &waiting).await.is_empty());
}
