//! The search of the person who gives a linked repository with no grant: the author of the
//! connection or of a link, with the GitHub account of their sign-in. Their access on GitHub makes
//! a grant. With no such person, the links of the repository stop after 14 days.

use scylla_domain::identity::actors::ActorId;
use scylla_domain::integrations::apps::VcsAppId;
use scylla_domain::integrations::connections::{GitHubPerson, VcsConnection, VcsConnectionId};
use scylla_domain::tenancy::workspaces::WorkspaceId;
use time::{Duration, OffsetDateTime};
use tokio::task::JoinSet;
use tracing::Instrument;

use super::access::{self, Access, Repository};
use super::credentials;
use super::person::log_links;
use super::scope::RECENT;
use super::store::{self, grants, people, unproved};
use crate::features::identity::providers::GitHubSettings;
use crate::features::integrations::reports::notices;
use crate::features::integrations::IntegrationContext;
use crate::features::notifications;
use crate::Error;

/// The most GitHub accounts of one search.
const ACCOUNTS: usize = 5;

/// The most repositories that a connect asks for at the same time.
const PARALLEL: usize = 5;

/// The time to connect the account again before the links that no person gives stop.
const WAIT: Duration = Duration::days(14);

/// The person of a lost grant that names nobody. The ids of GitHub start at 1.
const NOBODY: i64 = 0;

/// The result of a search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Settled {
    /// A person has access: the repository has a grant.
    Proved,
    /// GitHub confirms the access of no author.
    NotProved,
    /// A call failed, and no other author has access.
    Unknown,
}

/// The installation that a person connects again.
pub(super) struct Kept<'a> {
    /// The workspace.
    pub(super) workspace: WorkspaceId,
    /// The App of the instance, or `None` for the App of the settings.
    pub(super) app: Option<VcsAppId>,
    /// The id of the installation.
    pub(super) installation: String,
    /// The login of the account.
    pub(super) account: &'a str,
}

/// Looks for an author who has access to a linked repository with no grant, and keeps their grant.
/// A failed call to GitHub is not an error: it gives `Unknown`. The account `known` gets no question:
/// GitHub told before that it has no access.
pub(super) async fn settle(
    ctx: &IntegrationContext,
    connection: &VcsConnection,
    external_id: &str,
    full_name: &str,
    known: Option<i64>,
) -> Result<Settled, Error> {
    // Find the GitHub accounts of the authors, and the App.
    let mut accounts = accounts(ctx, connection.id, external_id).await?;
    accounts.retain(|account| Some(*account) != known);
    if accounts.is_empty() {
        return Ok(Settled::NotProved);
    }
    let app = match credentials::app_of(ctx, connection).await {
        Ok(app) => app,
        Err(Error::Rejected(_)) => return Ok(Settled::Unknown),
        Err(error) => return Err(error),
    };
    let asked = Repository::of(&app, connection, external_id, full_name)?;

    // Ask GitHub for each account, and keep the first one with access.
    let mut settled = Settled::NotProved;
    for account in accounts {
        match access::ask_account(ctx, &asked, account).await {
            Ok(Access::Given { person, .. }) => {
                let mut tx = ctx.pool.begin().await?;
                store::lock(&mut tx, connection.id).await?;
                grants::prove(&mut tx, connection.id, &person, external_id).await?;
                people::count_limited(&mut tx, connection.id).await?;
                tx.commit().await?;
                return Ok(Settled::Proved);
            }
            Ok(Access::Ended | Access::Unknown) => {}
            Err(Error::Rejected(refusal)) => {
                let (connection, error) = (connection.id, refusal.message);
                tracing::warn!(%connection, %error, "the access to a linked repository is unknown");
                settled = Settled::Unknown;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(settled)
}

/// Returns `true` when a read of a linked repository with no grant can continue. Looks for its
/// person at most one time each 5 minutes. With no person, the reads continue until the end of the
/// wait, and a failed search never ends them.
pub(super) async fn passes(
    ctx: &IntegrationContext,
    connection: &VcsConnection,
    external_id: &str,
    full_name: &str,
) -> Result<bool, Error> {
    // Take the search, when it is time for a new one.
    let mut tx = ctx.pool.begin().await?;
    let seconds = RECENT.as_seconds_f64();
    let claimed = unproved::claim(&mut tx, connection.id, external_id, seconds).await?;
    tx.commit().await?;
    if !claimed {
        return Ok(true);
    }

    // Look for the person. A grant that another call lost in the meantime refuses the read.
    match settle(ctx, connection, external_id, full_name, None).await? {
        Settled::Proved => {
            let mut tx = ctx.pool.begin().await?;
            let grant = grants::find(&mut tx, connection.id, external_id).await?;
            tx.commit().await?;
            Ok(grant.is_some_and(|grant| !grant.lost))
        }
        Settled::Unknown => Ok(true),
        Settled::NotProved => wait(ctx, connection, external_id).await,
    }
}

/// Returns the linked repositories with no grant that stop when a person connects an account
/// again: those that are not in the list `seen` of this person and that no author gives, when they are
/// the author of the connection. Another person stops none.
pub(super) async fn refused(
    ctx: &IntegrationContext,
    caller: ActorId,
    kept: Kept<'_>,
    (person, seen): (i64, &[String]),
) -> Result<Vec<String>, Error> {
    // Find the connection that the installation keeps, and its repositories with no grant.
    let mut tx = ctx.pool.begin().await?;
    let (id, account) = (&kept.installation, kept.account);
    let found = match store::kept(&mut tx, kept.workspace, kept.app, id, account).await? {
        Some(id) => store::find(&mut tx, id).await?,
        None => None,
    };
    let Some(found) = found.filter(|found| found.connection.created_by == caller) else {
        return Ok(Vec::new());
    };
    let waiting = unproved::list(&mut tx, found.connection.id, None).await?;
    tx.commit().await?;

    // Look for the person of each one with the new installation, some at the same time.
    let connection = VcsConnection {
        external_id: kept.installation,
        app_id: kept.app,
        ..found.connection
    };
    let mut waiting = waiting.into_iter();
    let (mut searches, mut refused) = (JoinSet::new(), Vec::new());
    loop {
        while searches.len() < PARALLEL {
            let Some(linked) = waiting.find(|linked| !seen.contains(&linked.external_id)) else {
                break;
            };
            let (ctx, connection) = (ctx.clone(), connection.clone());
            let search = async move {
                let (id, name) = (linked.external_id, &linked.full_name);
                let settled = settle(&ctx, &connection, &id, name, Some(person)).await?;
                Ok::<_, Error>((id, settled))
            };
            searches.spawn(search.in_current_span());
        }
        let Some(done) = searches.join_next().await else {
            return Ok(refused);
        };
        let stopped = |error| Err(Error::Internal(format!("a search of a person: {error}")));
        let (id, settled) = done.unwrap_or_else(stopped)?;
        if settled == Settled::NotProved {
            refused.push(id);
        }
    }
}

/// Starts the wait of a repository that no person gives, with a notice to the owners and the
/// admins, or stops its links after the end of the wait. Returns `true` while the reads continue.
async fn wait(
    ctx: &IntegrationContext,
    connection: &VcsConnection,
    external_id: &str,
) -> Result<bool, Error> {
    // Start the wait one time for the links of the repository.
    let (id, now) = (connection.id, OffsetDateTime::now_utc());
    let mut tx = ctx.pool.begin().await?;
    store::lock(&mut tx, id).await?;
    let due = unproved::due(&mut tx, id, external_id).await?;
    unproved::set_due(&mut tx, id, external_id, due.unwrap_or(now + WAIT)).await?;
    let Some(due) = due else {
        if let Some(first) = unproved::first_due(&mut tx, id).await? {
            notifications::emit(&mut tx, notices::unproved(connection, first)).await?;
        }
        tx.commit().await?;
        return Ok(true);
    };
    if due > now {
        tx.commit().await?;
        return Ok(true);
    }

    // Stop the links after the wait. A grant that another call made in the meantime stays.
    let nobody = GitHubPerson {
        id: NOBODY,
        login: String::new(),
    };
    let repository = [external_id.to_owned()];
    grants::refuse(&mut tx, id, &nobody, Some(&repository)).await?;
    let stopped = grants::stop_links(&mut tx, id).await?;
    people::count_limited(&mut tx, id).await?;
    let grant = grants::find(&mut tx, id, external_id).await?;
    tx.commit().await?;
    log_links(id, &stopped, &[]);
    Ok(grant.is_some_and(|grant| !grant.lost))
}

/// Returns the GitHub accounts of the author of a connection, then those of the authors of the
/// links of a repository, each one time. A sign-in on another GitHub than the one of the
/// connections does not count.
async fn accounts(
    ctx: &IntegrationContext,
    id: VcsConnectionId,
    external_id: &str,
) -> Result<Vec<i64>, Error> {
    // Read the identities of the authors.
    let mut tx = ctx.pool.begin().await?;
    let identities = unproved::identities(&mut tx, id, external_id).await?;
    tx.commit().await?;

    // Keep those of the GitHub of the connections.
    let github = ctx.settings.github_api_url.trim_end_matches('/');
    let mut accounts = Vec::new();
    for identity in identities {
        let settings = serde_json::from_value::<GitHubSettings>(identity.settings);
        let same = settings.is_ok_and(|found| found.api_url.trim_end_matches('/') == github);
        match identity.subject.parse() {
            Ok(account) if same && !accounts.contains(&account) => accounts.push(account),
            _ => {}
        }
    }
    accounts.truncate(ACCOUNTS);
    Ok(accounts)
}
