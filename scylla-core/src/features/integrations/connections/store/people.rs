//! The SQL of the administrator of a GitHub connection: the person who administers the account on
//! GitHub, and the counts of a connection with no administrator. Each function runs in the
//! transaction of the caller.

use scylla_domain::integrations::connections::{GitHubPerson, VcsConnectionId};
use scylla_extension::Tx;

use crate::Error;

/// Returns the administrator of a connection, or `None` for a connection with no administrator.
pub(crate) async fn admin(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
) -> Result<Option<GitHubPerson>, Error> {
    let row = sqlx::query!(
        "SELECT admin_person_id, admin_person_login FROM vcs_connections WHERE id = $1",
        id.to_db(),
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.and_then(|row| {
        Some(GitHubPerson {
            id: row.admin_person_id?,
            login: row.admin_person_login?,
        })
    }))
}

/// Sets the administrator of a connection.
pub(crate) async fn set_admin(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    person: &GitHubPerson,
) -> Result<(), Error> {
    sqlx::query!(
        "UPDATE vcs_connections
         SET admin_person_id = $2, admin_person_login = $3, updated_at = now()
         WHERE id = $1",
        id.to_db(),
        person.id,
        person.login,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Keeps the new login of the administrator of a connection. Another administrator stays.
pub(crate) async fn rename_admin(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    person: &GitHubPerson,
) -> Result<(), Error> {
    sqlx::query!(
        "UPDATE vcs_connections SET admin_person_login = $3
         WHERE id = $1 AND admin_person_id = $2",
        id.to_db(),
        person.id,
        person.login,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Removes a person as the administrator of a connection. Another administrator stays.
pub(crate) async fn clear_admin(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    person: i64,
) -> Result<(), Error> {
    sqlx::query!(
        "UPDATE vcs_connections
         SET admin_person_id = NULL, admin_person_login = NULL, updated_at = now()
         WHERE id = $1 AND admin_person_id = $2",
        id.to_db(),
        person,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Counts the repositories that a connection with no administrator gives: those with a grant, and
/// those linked with no grant. A connection with an administrator does not change.
pub(crate) async fn count_limited(tx: &mut Tx<'_>, id: VcsConnectionId) -> Result<(), Error> {
    sqlx::query!(
        "UPDATE vcs_connections c
         SET all_repositories = false, updated_at = now(),
             repository_count = (
                 SELECT count(*) FROM (
                     SELECT external_id FROM vcs_repository_grants
                     WHERE connection_id = $1 AND lost_at IS NULL
                     UNION
                     SELECT l.external_id FROM repository_links l
                     WHERE l.connection_id = $1
                       AND NOT EXISTS (SELECT 1 FROM vcs_repository_grants g
                                       WHERE g.connection_id = $1
                                         AND g.external_id = l.external_id)
                 ) given)
         WHERE c.id = $1 AND c.admin_person_id IS NULL",
        id.to_db(),
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
