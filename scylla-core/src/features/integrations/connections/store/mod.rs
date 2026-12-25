//! The SQL of the connections: one file for the reads of `vcs_connections`, one for its writes,
//! one for the health of the connections, one for the changes that the GitHub webhooks tell, one
//! for the grants of the repositories, one for the linked repositories that no person gives yet, one
//! for the administrator of a GitHub connection, one for the states of the installs, and one for the
//! counts of the deliveries.

mod connections;
pub(crate) mod deliveries;
pub(crate) mod grants;
pub(crate) mod health;
pub(crate) mod installations;
pub(crate) mod people;
mod row;
pub(crate) mod states;
pub(crate) mod unproved;
mod writes;

pub(crate) use connections::{
    delete, find, hooks, links, list, lock, project_workspace, sealed_token,
};
pub(crate) use row::Counted;
pub(crate) use writes::{
    insert_token, kept, replace_token, take_over, upsert_installation, Installation, Token,
};
