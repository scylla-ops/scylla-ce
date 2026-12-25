//! The fake server of the unit tests: a gRPC server with the calls of a runner. A script gives the
//! answers of the calls, for example the plain HTTP answer of a proxy, and the server signals each
//! call that it gets.

use std::convert::Infallible;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
use tokio::sync::mpsc;
use tonic::body::Body;
use tonic::codegen::{http, BoxFuture, BoxStream, Context, Poll, Service};
use tonic::server::NamedService;
use tonic::transport::server::TcpIncoming;
use tonic::transport::Server;
use tonic::{async_trait, Code, Request, Response, Status, Streaming};

/// The longest wait of a test for the end of a call. It is longer than each limit under test.
const GUARD: Duration = Duration::from_secs(60);

/// What the server gets from the runner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Call {
    /// The exchange of an assertion for a token.
    Exchange,
    /// The join of an App.
    Join,
    /// The opening of the stream.
    Open,
    /// A message on the open stream.
    Message,
}

/// The answer to a call.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Answer {
    /// The good answer.
    Good,
    /// A refusal of a gRPC server: an HTTP status and a gRPC status with no details.
    Refusal(u16, Code),
    /// An HTTP status with no gRPC status, as a proxy gives it.
    Plain(u16),
    /// No answer.
    Silence,
}

/// The end of a call in a service.
type Answered<T> = Result<Response<T>, Status>;

/// The answers that wait for their calls. A call with no answer in the script succeeds.
type Script = Arc<Mutex<Vec<(Call, Answer)>>>;

/// A fake server that runs. It stops at the end of the runtime of the test.
pub(crate) struct Fake {
    /// The URL of the server.
    pub(crate) url: String,
    /// The signals of the calls.
    calls: mpsc::UnboundedReceiver<Call>,
}

impl Fake {
    /// Waits until the server gets this call.
    pub(crate) async fn reached(&mut self, call: Call) {
        while self.calls.recv().await.expect("the server runs") != call {}
    }
}

/// Waits for a signal, pauses the clock, and returns the end of a call. The clock then moves to
/// the next timer each time that the runtime has no work, so the test does not wait a real time.
pub(crate) async fn pause_after<S, T>(
    signal: impl Future<Output = S>,
    call: impl Future<Output = T>,
) -> T {
    let pause = async {
        let _kept = signal.await;
        tokio::time::pause();
        std::future::pending::<T>().await
    };
    let ended = async {
        tokio::select! {
            ended = call => ended,
            ended = pause => ended,
        }
    };
    let guarded = tokio::time::timeout(GUARD, ended).await;
    guarded.expect("the call must have a limit")
}

/// Starts a fake server with a script, and with tokens of one day.
pub(crate) fn start(script: &[(Call, Answer)]) -> Fake {
    start_with(24 * 3600, script)
}

/// Starts a fake server with a script, and with tokens of this life in seconds.
pub(crate) fn start_with(token_life: i64, script: &[(Call, Answer)]) -> Fake {
    let incoming = TcpIncoming::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let url = format!("http://{}", incoming.local_addr().unwrap());
    let script = Script::new(Mutex::new(script.to_vec()));
    let (signal, calls) = mpsc::unbounded_channel();
    let good = Good {
        token_life,
        signal: signal.clone(),
    };
    let tokens = Front {
        inner: TokenServiceServer::new(good.clone()),
        script: script.clone(),
        signal: signal.clone(),
    };
    let agents = Front {
        inner: AgentServiceServer::new(good),
        script,
        signal,
    };
    let server = Server::builder().add_service(tokens).add_service(agents);
    tokio::spawn(server.serve_with_incoming(incoming));
    Fake { url, calls }
}

/// What stands before a service: it signals each call, and gives the answers of the script.
#[derive(Clone)]
struct Front<S> {
    /// The service that gives the good answers.
    inner: S,
    /// The answers that wait.
    script: Script,
    /// The signal of each call.
    signal: mpsc::UnboundedSender<Call>,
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
        // Signal the call, and take its answer from the script.
        let call = match request.uri().path().rsplit('/').next() {
            Some("ExchangeAppAssertion") => Call::Exchange,
            Some("JoinApp") => Call::Join,
            _ => Call::Open,
        };
        let _ = self.signal.send(call);
        let mut script = self.script.lock().unwrap();
        let place = script.iter().position(|(scripted, _)| *scripted == call);
        let answer = place.map(|place| script.remove(place).1);

        // Give it, or call the service.
        let (status, mut response) = match answer {
            None | Some(Answer::Good) => return Box::pin(self.inner.call(request)),
            Some(Answer::Silence) => {
                return Box::pin(async move {
                    let _kept = request;
                    std::future::pending().await
                })
            }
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
#[derive(Clone)]
struct Good {
    /// The life of a token, in seconds.
    token_life: i64,
    /// The signal of each message of a stream.
    signal: mpsc::UnboundedSender<Call>,
}

#[async_trait]
impl TokenService for Good {
    async fn exchange_app_assertion(
        &self,
        _request: Request<ExchangeAppAssertionRequest>,
    ) -> Answered<ExchangeAppAssertionResponse> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let token = IssuedToken {
            value: "token".to_owned(),
            expires_at: Some(Timestamp {
                seconds: now.as_secs() as i64 + self.token_life,
                nanos: 0,
            }),
        };
        Ok(Response::new(ExchangeAppAssertionResponse {
            token: Some(token),
        }))
    }

    async fn join_app(&self, _request: Request<JoinAppRequest>) -> Answered<JoinAppResponse> {
        Ok(Response::new(JoinAppResponse::default()))
    }

    async fn exchange_id_token(
        &self,
        _request: Request<ExchangeIdTokenRequest>,
    ) -> Answered<ExchangeIdTokenResponse> {
        Err(Status::unimplemented(""))
    }

    async fn refresh(&self, _request: Request<RefreshRequest>) -> Answered<RefreshResponse> {
        Err(Status::unimplemented(""))
    }

    async fn sign_out(&self, _request: Request<SignOutRequest>) -> Answered<SignOutResponse> {
        Err(Status::unimplemented(""))
    }

    async fn exchange_api_token(
        &self,
        _request: Request<ExchangeApiTokenRequest>,
    ) -> Answered<ExchangeApiTokenResponse> {
        Err(Status::unimplemented(""))
    }

    async fn exchange_ci_token(
        &self,
        _request: Request<ExchangeCiTokenRequest>,
    ) -> Answered<ExchangeCiTokenResponse> {
        Err(Status::unimplemented(""))
    }
}

#[async_trait]
impl AgentService for Good {
    type OpenStreamStream = BoxStream<OpenStreamResponse>;

    async fn open_stream(
        &self,
        request: Request<Streaming<OpenStreamRequest>>,
    ) -> Answered<Self::OpenStreamStream> {
        let (mut messages, signal) = (request.into_inner(), self.signal.clone());
        tokio::spawn(async move {
            while let Ok(Some(_)) = messages.message().await {
                let _ = signal.send(Call::Message);
            }
        });
        Ok(Response::new(Box::pin(tokio_stream::pending())))
    }

    async fn get_agent_stats(
        &self,
        _request: Request<GetAgentStatsRequest>,
    ) -> Answered<GetAgentStatsResponse> {
        Err(Status::unimplemented(""))
    }

    async fn list_agent_stats(
        &self,
        _request: Request<ListAgentStatsRequest>,
    ) -> Answered<ListAgentStatsResponse> {
        Err(Status::unimplemented(""))
    }

    async fn get_slot_usage(
        &self,
        _request: Request<GetSlotUsageRequest>,
    ) -> Answered<GetSlotUsageResponse> {
        Err(Status::unimplemented(""))
    }

    async fn get_agent_metrics(
        &self,
        _request: Request<GetAgentMetricsRequest>,
    ) -> Answered<GetAgentMetricsResponse> {
        Err(Status::unimplemented(""))
    }
}
