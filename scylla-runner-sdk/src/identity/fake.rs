//! The fake server of the unit tests: a gRPC server with the calls of a runner. A script gives the
//! answers of the calls, for example the plain HTTP answer of a proxy.

use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use prost_types::Timestamp;
use scylla_proto::agents::v1::agent_service_server::{AgentService, AgentServiceServer};
use scylla_proto::agents::v1::{
    GetAgentMetricsRequest, GetAgentMetricsResponse, GetAgentStatsRequest, GetAgentStatsResponse,
    GetSlotUsageRequest, GetSlotUsageResponse, ListAgentStatsRequest, ListAgentStatsResponse,
    OpenStreamRequest, OpenStreamResponse,
};
use scylla_proto::auth::v1::token_service_server::{TokenService, TokenServiceServer};
use scylla_proto::auth::v1::{
    ExchangeApiTokenRequest, ExchangeApiTokenResponse, ExchangeAppAssertionRequest,
    ExchangeAppAssertionResponse, ExchangeCiTokenRequest, ExchangeCiTokenResponse,
    ExchangeIdTokenRequest, ExchangeIdTokenResponse, IssuedToken, JoinAppRequest, JoinAppResponse,
    RefreshRequest, RefreshResponse, SignOutRequest, SignOutResponse,
};
use tonic::body::Body;
use tonic::codegen::{http, BoxFuture, BoxStream, Context, Poll, Service};
use tonic::server::NamedService;
use tonic::transport::server::TcpIncoming;
use tonic::transport::Server;
use tonic::{async_trait, Code, Request, Response, Status, Streaming};

/// A call of the runner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Call {
    /// The exchange of an assertion for a token.
    Exchange,
    /// The join of an App.
    Join,
    /// The opening of the stream.
    Open,
}

/// The answer to a call.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Answer {
    /// A refusal of a gRPC server: an HTTP status and a gRPC status with no details.
    Refusal(u16, Code),
    /// An HTTP status with no gRPC status, as a proxy gives it.
    Plain(u16),
}

/// The answers that wait for their calls. A call with no answer in the script succeeds.
type Script = Arc<Mutex<Vec<(Call, Answer)>>>;

/// Starts a fake server with a script, and returns its URL. The server stops at the end of the
/// runtime of the test.
pub(crate) fn start(script: &[(Call, Answer)]) -> String {
    let incoming = TcpIncoming::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let url = format!("http://{}", incoming.local_addr().unwrap());
    let script = Script::new(Mutex::new(script.to_vec()));
    let tokens = Front {
        inner: TokenServiceServer::new(Good),
        script: script.clone(),
    };
    let agents = Front {
        inner: AgentServiceServer::new(Good),
        script,
    };
    let server = Server::builder().add_service(tokens).add_service(agents);
    tokio::spawn(server.serve_with_incoming(incoming));
    url
}

/// What stands before a service: it gives the answers of the script.
#[derive(Clone)]
struct Front<S> {
    /// The service that gives the good answers.
    inner: S,
    /// The answers that wait.
    script: Script,
}

impl<S: NamedService> NamedService for Front<S> {
    const NAME: &'static str = S::NAME;
}

impl<S> Service<http::Request<Body>> for Front<S>
where
    S: Service<http::Request<Body>, Response = http::Response<Body>, Error = Infallible>,
    S::Future: Send + 'static,
{
    type Response = http::Response<Body>;
    type Error = Infallible;
    type Future = BoxFuture<Self::Response, Self::Error>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: http::Request<Body>) -> Self::Future {
        // Take the answer of this call from the script.
        let call = match request.uri().path().rsplit('/').next() {
            Some("ExchangeAppAssertion") => Call::Exchange,
            Some("JoinApp") => Call::Join,
            _ => Call::Open,
        };
        let mut script = self.script.lock().unwrap();
        let place = script.iter().position(|(scripted, _)| *scripted == call);
        let answer = place.map(|place| script.remove(place).1);

        // Give it, or call the service.
        let (status, mut response) = match answer {
            None => return Box::pin(self.inner.call(request)),
            Some(Answer::Refusal(status, code)) => {
                (status, Status::new(code, "refused").into_http())
            }
            Some(Answer::Plain(status)) => (status, http::Response::default()),
        };
        *response.status_mut() = http::StatusCode::from_u16(status).unwrap();
        Box::pin(async move { Ok(response) })
    }
}

/// The services that give the good answers.
struct Good;

#[async_trait]
impl TokenService for Good {
    async fn exchange_app_assertion(
        &self,
        _request: Request<ExchangeAppAssertionRequest>,
    ) -> Result<Response<ExchangeAppAssertionResponse>, Status> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let token = IssuedToken {
            value: "token".to_owned(),
            expires_at: Some(Timestamp {
                seconds: now.as_secs() as i64 + 3600,
                nanos: 0,
            }),
        };
        Ok(Response::new(ExchangeAppAssertionResponse {
            token: Some(token),
        }))
    }

    async fn join_app(
        &self,
        _request: Request<JoinAppRequest>,
    ) -> Result<Response<JoinAppResponse>, Status> {
        Ok(Response::new(JoinAppResponse::default()))
    }

    async fn exchange_id_token(
        &self,
        _request: Request<ExchangeIdTokenRequest>,
    ) -> Result<Response<ExchangeIdTokenResponse>, Status> {
        Err(Status::unimplemented(""))
    }

    async fn refresh(
        &self,
        _request: Request<RefreshRequest>,
    ) -> Result<Response<RefreshResponse>, Status> {
        Err(Status::unimplemented(""))
    }

    async fn sign_out(
        &self,
        _request: Request<SignOutRequest>,
    ) -> Result<Response<SignOutResponse>, Status> {
        Err(Status::unimplemented(""))
    }

    async fn exchange_api_token(
        &self,
        _request: Request<ExchangeApiTokenRequest>,
    ) -> Result<Response<ExchangeApiTokenResponse>, Status> {
        Err(Status::unimplemented(""))
    }

    async fn exchange_ci_token(
        &self,
        _request: Request<ExchangeCiTokenRequest>,
    ) -> Result<Response<ExchangeCiTokenResponse>, Status> {
        Err(Status::unimplemented(""))
    }
}

#[async_trait]
impl AgentService for Good {
    type OpenStreamStream = BoxStream<OpenStreamResponse>;

    async fn open_stream(
        &self,
        _request: Request<Streaming<OpenStreamRequest>>,
    ) -> Result<Response<Self::OpenStreamStream>, Status> {
        Ok(Response::new(Box::pin(tokio_stream::pending())))
    }

    async fn get_agent_stats(
        &self,
        _request: Request<GetAgentStatsRequest>,
    ) -> Result<Response<GetAgentStatsResponse>, Status> {
        Err(Status::unimplemented(""))
    }

    async fn list_agent_stats(
        &self,
        _request: Request<ListAgentStatsRequest>,
    ) -> Result<Response<ListAgentStatsResponse>, Status> {
        Err(Status::unimplemented(""))
    }

    async fn get_slot_usage(
        &self,
        _request: Request<GetSlotUsageRequest>,
    ) -> Result<Response<GetSlotUsageResponse>, Status> {
        Err(Status::unimplemented(""))
    }

    async fn get_agent_metrics(
        &self,
        _request: Request<GetAgentMetricsRequest>,
    ) -> Result<Response<GetAgentMetricsResponse>, Status> {
        Err(Status::unimplemented(""))
    }
}
