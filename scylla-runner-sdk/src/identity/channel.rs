//! The gRPC channel to the server, with TLS for an `https` URL. The server can have a certificate
//! from a public authority or from an authority of the system. The channel reads each HTTP answer
//! before tonic, because only the HTTP answer tells a refusal of the server from one of a proxy.

use std::error::Error;
use std::future::Future;
use std::time::Duration;

use tokio::time::timeout;
use tonic::body::Body;
use tonic::codegen::{http, BoxFuture, Context, Poll, Service};
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};
use tonic::Status;

use crate::runner::RunnerError;

/// The longest wait for a connection, and for the answer to a join, to an exchange of a token and
/// to an opening of the stream. It is shorter than the 30 seconds after which the supervisor sees
/// a stable stream: a blocked opening then makes the wait before the next connection grow.
const ANSWER_LIMIT: Duration = Duration::from_secs(20);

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
    let step = format!("the connection to {url}");
    answer_in_time(&step, endpoint.connect())
        .await?
        .map(ServerChannel)
        .map_err(fail)
}

/// Waits for the answer to a call, at most for the limit. At the limit, the error is a connection
/// failure that names the step.
pub(crate) async fn answer_in_time<T>(
    step: &str,
    call: impl Future<Output = T>,
) -> Result<T, RunnerError> {
    let seconds = ANSWER_LIMIT.as_secs();
    timeout(ANSWER_LIMIT, call)
        .await
        .map_err(|_| RunnerError::Connection(format!("{step}: no answer in {seconds} seconds")))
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

#[cfg(test)]
mod tests {
    use tokio::net::TcpListener;

    use super::*;
    use crate::identity::fake;

    /// A server that takes the connection and never answers to TLS ends the connection at the
    /// limit.
    #[tokio::test]
    async fn connect_with_no_answer_ends_at_the_limit() {
        // given
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://{}", listener.local_addr().unwrap());
        let accepted = async { listener.accept().await.unwrap() };

        // when
        let ended = fake::pause_after(accepted, connect(&url)).await;

        // then
        let Err(RunnerError::Connection(text)) = ended.map(drop) else {
            panic!("the connection did not fail");
        };
        assert_eq!(
            text,
            format!("the connection to {url}: no answer in 20 seconds")
        );
    }
}
