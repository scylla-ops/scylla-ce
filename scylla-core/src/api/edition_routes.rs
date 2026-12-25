//! The layers of the HTTP routes of an edition: the IP address of the client for the route, and a log
//! line for each call with no IP address.

use axum::extract::Request;
use axum::middleware::map_request;
use axum::Router;
use scylla_extension::ClientIp;

use super::request_log::RequestLog;
use crate::features::identity::sessions::Client;
use crate::infra::logs::LogClientIp;

/// Adds the layers to the routes of an edition.
pub(super) fn with_layers(routes: Router, trust_forwarded: bool) -> Router {
    let add_ip = map_request(move |mut request: Request| async move {
        let client = Client::of_http(request.headers(), request.extensions(), trust_forwarded);
        request.extensions_mut().insert(ClientIp(client.ip));
        request
    });
    routes
        .layer(add_ip)
        .layer(RequestLog::new(trust_forwarded, LogClientIp::Off))
}
