//! The dispatch of what a webhook or a poll brings: a Git event goes to the runs of each linked
//! project of its repository, a re-run goes to the re-runs, and a change of an installation goes
//! to its connections.

use std::sync::Arc;

use scylla_domain::integrations::apps::VcsAppId;
use scylla_domain::integrations::connections::ConnectionState;
use scylla_domain::integrations::events::{GitChange, GitEvent};
use scylla_domain::integrations::VcsProvider;
use scylla_domain::projects::ProjectId;
use scylla_extension::Tx;
use tokio::task::JoinSet;
use tracing::Instrument;

use super::check;
use super::installations::{self, InstallationChange};
use super::rerun::{self, RerunRequest};
use super::runs;
use super::store::{self, Delivery};
use super::turns::Turn;
use crate::features::integrations::links::store::{self as links, Linked};
use crate::features::integrations::polling::heads;
use crate::features::integrations::IntegrationContext;
use crate::Error;

/// What a delivery asks for.
pub(crate) enum Incoming {
    /// A Git event of a repository.
    Git(Box<GitEvent>),
    /// A person asked GitHub for a new run of a check.
    Rerun(RerunRequest),
    /// A change of an installation of the GitHub App.
    Installation(InstallationChange),
    /// A delivery that Scylla does not use.
    Ignored,
}

/// The linked projects that an event goes to.
#[derive(Clone, Debug)]
pub(crate) enum Scope {
    /// Each link of a repository of a GitHub installation.
    GitHub {
        /// The App of the instance, or `None` for the App of the settings.
        app: Option<VcsAppId>,
        /// The id of the installation.
        installation: String,
        /// The id of the repository, or `None` for a delivery with no repository.
        repository: Option<String>,
    },
    /// Each GitLab link of a project of GitLab.
    GitLab {
        /// The id of the GitLab project.
        repository: String,
    },
    /// The link of one Scylla project: the project of a GitLab webhook.
    Project(ProjectId),
}

/// The links of one repository on one connection, with the turn of an event there.
type Place = (Turn, Vec<Linked>);

/// Runs what a delivery asks for. A failure of one project goes to the log, and the other
/// projects still get the event. Returns the first failure.
async fn run(
    ctx: &IntegrationContext,
    scope: Option<&Scope>,
    incoming: Incoming,
    places: Vec<Place>,
) -> Result<(), Error> {
    match incoming {
        Incoming::Git(_) | Incoming::Rerun(_) => give(ctx, incoming, places).await,
        Incoming::Installation(change) => match scope {
            Some(Scope::GitHub { app, .. }) => installations::apply(ctx, *app, &change).await,
            _ => Ok(()),
        },
        Incoming::Ignored => Ok(()),
    }
}

/// Gives an event to its links. Each connection has its own work, so a connection that waits for
/// GitHub does not delay the links of the others.
async fn give(
    ctx: &IntegrationContext,
    incoming: Incoming,
    places: Vec<Place>,
) -> Result<(), Error> {
    // Start the work of each connection.
    let incoming = Arc::new(incoming);
    let mut works = JoinSet::new();
    for place in places {
        let (ctx, incoming) = (ctx.clone(), Arc::clone(&incoming));
        let work = async move { give_links(&ctx, place, &incoming).await };
        works.spawn(work.in_current_span());
    }

    // Wait for each one, and keep the first failure.
    let mut first = Ok(());
    while let Some(done) = works.join_next().await {
        let stopped = |error| Err(Error::Internal(format!("the work of an event: {error}")));
        first = first.and(done.unwrap_or_else(stopped));
    }
    first
}

/// Gives an event to the links of one repository on one connection, after the events that arrived
/// before. A link of GitHub gets it only when a person still gives the repository.
async fn give_links(
    ctx: &IntegrationContext,
    (turn, links): Place,
    incoming: &Incoming,
) -> Result<(), Error> {
    // Check the access of the person during the wait, one time: the links have the same grant.
    let github = links
        .iter()
        .find(|link| link.provider == VcsProvider::GitHub);
    let check = async {
        match github {
            Some(linked) => check::access(ctx, &linked.link).await,
            None => Ok(()),
        }
    };
    let (checked, ()) = tokio::join!(check, turn.wait());
    if let Err(error) = checked {
        links.iter().for_each(|linked| log(linked, &error));
        return Err(error);
    }

    // Do the work of each link that is still there: a link can end during the work of another one.
    let mut first = Ok(());
    for linked in &links {
        let done = match check::still_linked(ctx, &linked.link).await {
            Ok(Some(now)) => work(ctx, &now, incoming).await,
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        if let Err(error) = &done {
            log(linked, error);
        }
        first = first.and(done);
    }
    first
}

/// Does the work of an event for one link.
async fn work(ctx: &IntegrationContext, linked: &Linked, incoming: &Incoming) -> Result<(), Error> {
    match incoming {
        Incoming::Git(event) => git(ctx, linked, event).await,
        Incoming::Rerun(request) => rerun::handle(ctx, linked, request).await,
        Incoming::Installation(_) | Incoming::Ignored => Ok(()),
    }
}

/// Gives a Git event to a link: it keeps the head, so a poll does not find it again, then it starts
/// the runs.
async fn git(ctx: &IntegrationContext, linked: &Linked, event: &GitEvent) -> Result<(), Error> {
    // Keep the head of the ref, or forget the head of a closed pull request.
    let project = linked.link.project_id;
    let mut tx = ctx.pool.begin().await?;
    match &event.change {
        GitChange::Push { .. } | GitChange::PullRequest { .. } => {
            heads::keep(&mut tx, project, &event.head_ref(), &event.commit.sha).await?;
        }
        GitChange::Closed { .. } => heads::forget(&mut tx, project, &event.head_ref()).await?,
        GitChange::Tag { .. } => {}
    }
    tx.commit().await?;

    // Start the runs of the link.
    runs::handle(ctx, linked, event).await
}

/// Returns the links of the scope of an event whose link and connection are active, in one group
/// for each connection. Another delivery than an event has no link.
pub(super) async fn active_links(
    tx: &mut Tx<'_>,
    scope: &Scope,
    incoming: &Incoming,
) -> Result<Vec<Vec<Linked>>, Error> {
    // Find the projects of the scope.
    if !matches!(incoming, Incoming::Git(_) | Incoming::Rerun(_)) {
        return Ok(Vec::new());
    }
    let projects = match scope {
        Scope::GitHub {
            app,
            installation,
            repository: Some(repository),
        } => store::github_projects(tx, *app, installation, repository).await?,
        Scope::GitHub { .. } => Vec::new(),
        Scope::GitLab { repository } => {
            store::projects_of(tx, VcsProvider::GitLab, repository).await?
        }
        Scope::Project(project) => vec![*project],
    };

    // Read their links, and keep the active ones.
    let mut found: Vec<Vec<Linked>> = Vec::new();
    for project in projects {
        let linked = links::find(tx, project).await?;
        let active = |linked: &Linked| linked.link.state == ConnectionState::Active;
        let Some(linked) = linked.filter(active) else {
            continue;
        };
        let connection = linked.link.connection_id;
        let mut groups = found.iter_mut();
        match groups.find(|group| group[0].link.connection_id == connection) {
            Some(group) => group.push(linked),
            None => found.push(vec![linked]),
        }
    }
    Ok(found)
}

/// Logs the failure of the work of one project.
fn log(linked: &Linked, error: &Error) {
    let project = linked.link.project_id;
    tracing::warn!(%project, %error, "an event of the provider did not run");
}

/// Starts the work of a new delivery in a task. An event takes its turn on each connection before
/// the task starts, so the calls of this function give the order of the events.
pub(super) fn start(
    ctx: &IntegrationContext,
    delivery: &Delivery<'_>,
    scope: Option<Scope>,
    incoming: Incoming,
    links: Vec<Vec<Linked>>,
) {
    // Take the turns.
    let place = |links: Vec<Linked>| {
        let link = &links[0].link;
        let turn = ctx.turns.take(link.connection_id, &link.external_id);
        (turn, links)
    };
    let places: Vec<Place> = links.into_iter().map(place).collect();

    // Do the work, then keep its end.
    let (ctx, provider, key) = (ctx.clone(), delivery.provider, delivery.key.to_owned());
    let work = async move {
        let done = run(&ctx, scope.as_ref(), incoming, places).await;
        finish(&ctx, provider, &key, done).await;
    };
    tokio::spawn(work.in_current_span());
}

/// Keeps the end of the work of a delivery, and the error of a failure.
async fn finish(
    ctx: &IntegrationContext,
    provider: VcsProvider,
    key: &str,
    done: Result<(), Error>,
) {
    let error = done.err().map(|error| error.to_string());
    let kept = async {
        let mut tx = ctx.pool.begin().await?;
        store::processed(&mut tx, provider, key, error.as_deref()).await?;
        tx.commit().await?;
        Ok::<(), Error>(())
    };
    if let Err(error) = kept.await {
        tracing::warn!(%error, key, "the end of a delivery was not kept");
    }
}

/// Gives a Git event that a poll found to the path of a webhook: its key is kept one time, then
/// the event runs in a task, so it does not delay the polls. Returns `false` when the key was kept before.
pub(crate) async fn polled(
    ctx: &IntegrationContext,
    delivery: &Delivery<'_>,
    scope: &Scope,
    event: GitEvent,
) -> Result<bool, Error> {
    // Keep the key one time, and find the links of the event.
    let incoming = Incoming::Git(Box::new(event));
    let mut tx = ctx.pool.begin().await?;
    let new = store::receive(&mut tx, delivery).await?;
    let links = match new {
        true => active_links(&mut tx, scope, &incoming).await?,
        false => Vec::new(),
    };
    tx.commit().await?;

    // Do the work in a task.
    if new {
        start(ctx, delivery, Some(scope.clone()), incoming, links);
    }
    Ok(new)
}
