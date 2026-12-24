//! The kind of an identity provider, read from its row.

use super::github::GitHubSettings;
use super::oidc::OidcSettings;
use super::store::ProviderRow;
use crate::Error;

/// The kind of a provider, with its settings.
pub(super) enum Kind {
    /// An OpenID Connect provider.
    Oidc(OidcSettings),
    /// GitHub or GitHub Enterprise Server.
    GitHub(GitHubSettings),
}

/// Reads the kind and the settings of a provider.
pub(super) fn kind(provider: &ProviderRow) -> Result<Kind, Error> {
    let settings = provider.settings.clone();
    let invalid = |error: serde_json::Error| {
        Error::Internal(format!(
            "the settings of {} are not valid: {error}",
            provider.slug
        ))
    };
    match provider.kind.as_str() {
        "oidc" => serde_json::from_value(settings)
            .map(Kind::Oidc)
            .map_err(invalid),
        "github" => serde_json::from_value(settings)
            .map(Kind::GitHub)
            .map_err(invalid),
        other => Err(Error::Internal(format!("unknown provider kind {other}"))),
    }
}
