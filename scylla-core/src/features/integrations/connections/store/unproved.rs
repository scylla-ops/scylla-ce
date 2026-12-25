//! The SQL of the linked repositories of a GitHub connection that no person gives yet: a repository
//! with no grant, the GitHub accounts of the authors, the last search and the end of the wait. Each
//! function runs in the transaction of the caller.

use scylla_domain::integrations::connections::VcsConnectionId;
use scylla_extension::Tx;
use serde_json::Value;
use sqlx::types::Json;
use time::OffsetDateTime;

use crate::Error;

/// A linked repository with no grant.
pub(crate) struct Unproved {
    /// The id of the repository.
    pub(crate) external_id: String,
    /// The full name of the repository.
    pub(crate) full_name: String,
}

/// An identity of a GitHub provider of the sign-in.
pub(crate) struct Identity {
    /// The id of the person on this GitHub.
    pub(crate) subject: String,
    /// The settings of the provider, in JSON.
    pub(crate) settings: Value,
}

/// Returns the linked repositories of a connection that have no grant: each one, or only the
/// repository `only`.
pub(crate) async fn list(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    only: Option<&str>,
) -> Result<Vec<Unproved>, Error> {
    let rows = sqlx::query_as!(
        Unproved,
        "SELECT DISTINCT ON (l.external_id) l.external_id, l.full_name
         FROM repository_links l
         WHERE l.connection_id = $1 AND ($2::text IS NULL OR l.external_id = $2)
           AND NOT EXISTS (SELECT 1 FROM vcs_repository_grants g
                           WHERE g.connection_id = l.connection_id
                             AND g.external_id = l.external_id)
         ORDER BY l.external_id, l.created_at DESC",
        id.to_db(),
        only,
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows)
}

/// Returns the GitHub identities of the author of a connection, then those of the authors of the
/// links of a repository on this connection, the oldest link first.
pub(crate) async fn identities(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    repository: &str,
) -> Result<Vec<Identity>, Error> {
    let rows = sqlx::query!(
        r#"SELECT i.subject, p.settings AS "settings: Json<Value>"
           FROM (SELECT 0 AS place, created_by, created_at FROM vcs_connections WHERE id = $1
                 UNION ALL
                 SELECT 1, created_by, created_at FROM repository_links
                 WHERE connection_id = $1 AND external_id = $2) author
           JOIN external_identities i ON i.user_id = author.created_by
           JOIN identity_providers p ON p.id = i.provider_id AND p.kind = 'github'
           ORDER BY author.place, author.created_at, i.linked_at, i.subject"#,
        id.to_db(),
        repository,
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Identity {
            subject: row.subject,
            settings: row.settings.0,
        })
        .collect())
}

/// Takes the search of a linked repository when the last one is older than `seconds`. Returns
/// `false` when another read took it.
pub(crate) async fn claim(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    repository: &str,
    seconds: f64,
) -> Result<bool, Error> {
    let claimed = sqlx::query!(
        "UPDATE repository_links SET access_checked_at = now()
         WHERE connection_id = $1 AND external_id = $2
           AND (access_checked_at IS NULL
                OR access_checked_at <= now() - make_interval(secs => $3))",
        id.to_db(),
        repository,
        seconds,
    )
    .execute(&mut **tx)
    .await?;
    Ok(claimed.rows_affected() > 0)
}

/// Returns the time when the links of a repository stop, or `None` before the first search with
/// no proof.
pub(crate) async fn due(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    repository: &str,
) -> Result<Option<OffsetDateTime>, Error> {
    let due = sqlx::query_scalar!(
        "SELECT min(access_due_at) FROM repository_links
         WHERE connection_id = $1 AND external_id = $2",
        id.to_db(),
        repository,
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(due)
}

/// Sets the time when the links of a repository stop, for the links that have none.
pub(crate) async fn set_due(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    repository: &str,
    due: OffsetDateTime,
) -> Result<(), Error> {
    sqlx::query!(
        "UPDATE repository_links SET access_due_at = $3
         WHERE connection_id = $1 AND external_id = $2 AND access_due_at IS NULL",
        id.to_db(),
        repository,
        due,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Returns the first time to come when an active link of a connection stops, of the repositories
/// with no grant.
pub(crate) async fn first_due(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
) -> Result<Option<OffsetDateTime>, Error> {
    let due = sqlx::query_scalar!(
        "SELECT min(l.access_due_at) FROM repository_links l
         WHERE l.connection_id = $1 AND l.state = 'active' AND l.access_due_at > now()
           AND NOT EXISTS (SELECT 1 FROM vcs_repository_grants g
                           WHERE g.connection_id = l.connection_id
                             AND g.external_id = l.external_id)",
        id.to_db(),
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(due)
}
