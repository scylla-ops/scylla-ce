//! The HTTP routes of an edition, next to its gRPC services, on the port of the server.

use std::net::IpAddr;
use std::sync::Arc;

use axum::Router;
use sqlx::PgPool;

use crate::{Edition, EditionBuilder, Gate, Notifier, ServiceContext};

/// A function that makes the HTTP routes of one plugin.
pub(crate) type MakeRoutes = Box<dyn Fn(&ServiceContext<'_>) -> Router + Send + Sync>;

/// The IP address of the client of a request to a route of an edition. The server puts it in the
/// extensions of the request, with its rule for the forwarded addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientIp(pub Option<IpAddr>);

impl Edition {
    /// Makes the HTTP routes of each plugin, with the values of `add_services`.
    pub fn http_routes(
        &self,
        pool: &PgPool,
        gate: &Arc<dyn Gate>,
        notifier: &Arc<dyn Notifier>,
        runner_image: &str,
    ) -> Router {
        let ctx = ServiceContext {
            pool,
            gate,
            notifier,
            edition: self,
            runner_image,
        };
        self.http
            .iter()
            .fold(Router::new(), |routes, make| routes.merge(make(&ctx)))
    }
}

impl EditionBuilder {
    /// Adds HTTP routes. They are public: the server checks no token for them. Each request has a
    /// `ClientIp`, and its log line has no IP address. The router must have no fallback, and a path
    /// that exists already stops the start.
    pub fn http<F>(mut self, make: F) -> Self
    where
        F: Fn(&ServiceContext<'_>) -> Router + Send + Sync + 'static,
    {
        self.edition.http.push(Box::new(make));
        self
    }
}
