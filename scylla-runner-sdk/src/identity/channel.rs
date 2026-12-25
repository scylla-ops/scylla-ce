//! The gRPC channel to the server, with TLS for an `https` URL. The server can have a certificate
//! from a public authority or from an authority of the system. The channel reads each HTTP answer
//! before tonic, because only the HTTP answer tells a refusal of the server from one of a proxy.

use std::error::Error;

use tonic::body::Body;
use tonic::codegen::{http, BoxFuture, Context, Poll, Service};
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};
use tonic::Status;

use crate::runner::RunnerError;

/// The channel to the server. An answer with an HTTP error and no gRPC status comes from a proxy:
/// it gives `Unavailable`, and never a refusal of the server.
#[derive(Clone)]
pub(crate) struct ServerChannel(Channel);

impl Service<http::Request<Body>> for ServerChannel {
    type Response = http::Response<Body>;
    type Error = Status;
    type Future = BoxFuture<Self::Response, Self::Error>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.0.poll_ready(cx).map_err(failure)
    }

    fn call(&mut self, request: http::Request<Body>) -> Self::Future {
        let answer = self.0.call(request);
        Box::pin(async move {
            let answer = answer.await.map_err(failure)?;
            let status = answer.status();
            if status != http::StatusCode::OK && !answer.headers().contains_key(Status::GRPC_STATUS)
            {
                return Err(Status::unavailable(format!(
                    "HTTP {} with no gRPC status: the answer does not come from the Scylla server",
                    status.as_u16()
                )));
            }
            Ok(answer)
        })
    }
}

/// Makes the status of a transport error, as the client of tonic does.
fn failure(error: tonic::transport::Error) -> Status {
    Status::from_error(Box::new(error))
}

/// Connects to the server.
pub(crate) async fn connect(url: &str) -> Result<ServerChannel, RunnerError> {
    let fail = |error: tonic::transport::Error| {
        RunnerError::Connection(format!("{url}: {}", causes(&error)))
    };
    let mut endpoint = Endpoint::from_shared(url.to_owned()).map_err(fail)?;
    if url.starts_with("https://") {
        let public = ClientTlsConfig::new().with_webpki_roots();
        endpoint = match endpoint
            .clone()
            .tls_config(public.clone().with_native_roots())
        {
            Ok(endpoint) => endpoint,
            Err(_) => endpoint.tls_config(public).map_err(fail)?,
        };
    }
    endpoint.connect().await.map(ServerChannel).map_err(fail)
}

/// The text of an error and of each cause under it, with no text two times in a row.
fn causes(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.ends_with(&cause_text) {
            text = format!("{text}: {cause_text}");
        }
        source = cause.source();
    }
    text
}
