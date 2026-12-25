//! The GitHub and GitLab connections of a workspace: `VcsConnectionService`, the install of the
//! GitHub App, the token of a GitLab service account, the counts of the webhook deliveries, and
//! the credentials and the scope of a connection that the other parts of the integration use.

mod access;
pub(crate) mod calls;
pub(crate) mod checks;
mod choices;
mod convert;
pub(crate) mod credentials;
mod grpc;
mod install;
mod mount;
mod person;
mod redirects;
mod repositories;
pub(crate) mod scope;
mod service;
mod settle;
mod setup_grpc;
mod stats;
mod stats_grpc;
pub(crate) mod store;
mod tokens;

#[cfg(test)]
mod tests;

pub(crate) use mount::mount;
