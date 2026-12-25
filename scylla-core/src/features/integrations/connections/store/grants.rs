//! The SQL of the `vcs_repository_grants` table: the person whose access gives a repository to a
//! GitHub connection, the end of this access, and the state that it gives to the links. Each
//! function runs in the transaction of the caller.

use std::collections::HashSet;

use scylla_domain::integrations::connections::{GitHubPerson, VcsConnectionId};
use scylla_domain::projects::ProjectId;
use scylla_extension::Tx;
use time::OffsetDateTime;

use super::installations::REPOSITORY_NOT_VISIBLE;
use crate::Error;

/// The grant of a repository.
pub(crate) struct Grant {
    /// The person who can access the repository.
    pub(crate) person: GitHubPerson,
    /// The time of the last answer of GitHub that gave the access.
    pub(crate) checked_at: OffsetDateTime,
    /// `true` when the access ended.
    pub(crate) lost: bool,
}

/// Returns the grant of a repository of a connection, or `None` for a repository with no grant.
pub(crate) async fn find(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    repository: &str,
) -> Result<Option<Grant>, Error> {
    let row = sqlx::query!(
        r#"SELECT person_id, person_login, checked_at, lost_at IS NOT NULL AS "lost!"
           FROM vcs_repository_grants WHERE connection_id = $1 AND external_id = $2"#,
        id.to_db(),
        repository,
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.map(|row| Grant {
        person: GitHubPerson {
            id: row.person_id,
            login: row.person_login,
        },
        checked_at: row.checked_at,
        lost: row.lost,
    }))
}

/// Returns the ids of the repositories that a connection with no administrator gives: those with
/// a grant that is not lost.
pub(crate) async fn given(tx: &mut Tx<'_>, id: VcsConnectionId) -> Result<HashSet<String>, Error> {
    let ids = sqlx::query_scalar!(
        "SELECT external_id FROM vcs_repository_grants
         WHERE connection_id = $1 AND lost_at IS NULL",
        id.to_db(),
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(ids.into_iter().collect())
}

/// Gives repositories to a connection from the access of a person. The grant of another person
/// stays, except a lost one.
pub(crate) async fn give(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    person: &GitHubPerson,
    repositories: &[String],
) -> Result<(), Error> {
    sqlx::query!(
        "INSERT INTO vcs_repository_grants AS g (connection_id, external_id, person_id,
                                                 person_login)
         SELECT $1, given.external_id, $3, $4
         FROM (SELECT DISTINCT unnest($2::text[]) AS external_id) given
         ON CONFLICT (connection_id, external_id) DO UPDATE SET
             person_id = EXCLUDED.person_id, person_login = EXCLUDED.person_login,
             checked_at = now(), lost_at = NULL
         WHERE g.lost_at IS NOT NULL OR g.person_id = EXCLUDED.person_id",
        id.to_db(),
        repositories,
        person.id,
        person.login,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Gives a repository with no grant to a connection, from the access of a person. A grant that
/// another call made first stays, also a lost one.
pub(crate) async fn prove(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    person: &GitHubPerson,
    repository: &str,
) -> Result<(), Error> {
    sqlx::query!(
        "INSERT INTO vcs_repository_grants (connection_id, external_id, person_id, person_login)
         SELECT id, $2, $3, $4 FROM vcs_connections WHERE id = $1
         ON CONFLICT (connection_id, external_id) DO NOTHING",
        id.to_db(),
        repository,
        person.id,
        person.login,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Writes a lost grant for each linked repository of a connection that has no grant, or only for
/// those of `only`, in the name of a person. The other grants stay.
pub(crate) async fn refuse(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    person: &GitHubPerson,
    only: Option<&[String]>,
) -> Result<(), Error> {
    sqlx::query!(
        "INSERT INTO vcs_repository_grants (connection_id, external_id, person_id, person_login,
                                            lost_at)
         SELECT DISTINCT connection_id, external_id, $2::bigint, $3::text, now()
         FROM repository_links
         WHERE connection_id = $1 AND ($4::text[] IS NULL OR external_id = ANY($4))
         ON CONFLICT (connection_id, external_id) DO NOTHING",
        id.to_db(),
        person.id,
        person.login,
        only,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Notes that a person still has the access of a grant, with their login now.
pub(crate) async fn confirm(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    repository: &str,
    person: &GitHubPerson,
) -> Result<(), Error> {
    sqlx::query!(
        "UPDATE vcs_repository_grants SET checked_at = now(), person_login = $4
         WHERE connection_id = $1 AND external_id = $2 AND person_id = $3 AND lost_at IS NULL",
        id.to_db(),
        repository,
        person.id,
        person.login,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Ends the grant of a repository, as `find` read it. A grant that changed after this read stays.
/// Returns `true` when the grant ended.
pub(crate) async fn lose(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    repository: &str,
    grant: &Grant,
) -> Result<bool, Error> {
    let ended = sqlx::query!(
        "UPDATE vcs_repository_grants SET lost_at = now()
         WHERE connection_id = $1 AND external_id = $2 AND person_id = $3 AND checked_at = $4
           AND lost_at IS NULL",
        id.to_db(),
        repository,
        grant.person.id,
        grant.checked_at,
    )
    .execute(&mut **tx)
    .await?;
    Ok(ended.rows_affected() > 0)
}

/// Ends the grants of a person on each repository that is not in `seen`.
pub(crate) async fn lose_others(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    person: i64,
    seen: &[String],
) -> Result<(), Error> {
    sqlx::query!(
        "UPDATE vcs_repository_grants SET lost_at = now()
         WHERE connection_id = $1 AND person_id = $2 AND lost_at IS NULL
           AND external_id <> ALL($3)",
        id.to_db(),
        person,
        seen,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Returns the ids of the linked repositories of a connection whose grant is lost.
pub(crate) async fn lost(tx: &mut Tx<'_>, id: VcsConnectionId) -> Result<Vec<String>, Error> {
    let ids = sqlx::query_scalar!(
        "SELECT external_id FROM vcs_repository_grants g
         WHERE connection_id = $1 AND lost_at IS NOT NULL
           AND EXISTS (SELECT 1 FROM repository_links l
                       WHERE l.connection_id = g.connection_id AND l.external_id = g.external_id)",
        id.to_db(),
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(ids)
}

/// Moves the active links of a connection with a lost grant to `needs_attention` with
/// `REPOSITORY_NOT_VISIBLE`. Returns their projects.
pub(crate) async fn stop_links(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
) -> Result<Vec<ProjectId>, Error> {
    let rows = sqlx::query_scalar!(
        "UPDATE repository_links l
         SET state = 'needs_attention', state_reason = $2, updated_at = now()
         FROM vcs_repository_grants g
         WHERE g.connection_id = $1 AND g.lost_at IS NOT NULL
           AND l.connection_id = g.connection_id AND l.external_id = g.external_id
           AND l.state = 'active'
         RETURNING l.project_id",
        id.to_db(),
        REPOSITORY_NOT_VISIBLE,
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().map(ProjectId::from_db).collect())
}

/// Moves the links of the repositories `seen` that stopped with `REPOSITORY_NOT_VISIBLE` back to
/// `active`, when their grant is not lost. Returns their projects.
pub(crate) async fn restore_links(
    tx: &mut Tx<'_>,
    id: VcsConnectionId,
    seen: &[String],
) -> Result<Vec<ProjectId>, Error> {
    let rows = sqlx::query_scalar!(
        "UPDATE repository_links l
         SET state = 'active', state_reason = NULL, updated_at = now()
         FROM vcs_repository_grants g
         WHERE g.connection_id = $1 AND g.lost_at IS NULL AND g.external_id = ANY($2)
           AND l.connection_id = g.connection_id AND l.external_id = g.external_id
           AND l.state = 'needs_attention' AND l.state_reason = $3
         RETURNING l.project_id",
        id.to_db(),
        seen,
        REPOSITORY_NOT_VISIBLE,
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().map(ProjectId::from_db).collect())
}
