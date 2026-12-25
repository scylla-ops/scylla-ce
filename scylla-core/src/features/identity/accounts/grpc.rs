//! The gRPC handler of `AccountService`. Its RPCs need no token: they make accounts and
//! sessions.

use scylla_domain::identity::sign_up_source::SignUpSource;
use scylla_extension::{Binding, IssuedToken};
use scylla_proto::accounts::v1 as pb;
use scylla_proto::accounts::v1::account_service_server::{AccountService, AccountServiceServer};
use scylla_proto::auth::v1::IssuedToken as PbToken;
use tonic::metadata::{MetadataMap, MetadataValue};
use tonic::{Request, Response, Status};

use super::service::{self, SignUp};
use super::verification::{self, Resends};
use super::{reset, AccountContext};
use crate::api::parse;
use crate::features::identity::providers::{self, pending};
use crate::features::identity::sessions::{cookie, Client, Opened};
use crate::Error;

/// Makes the service.
pub(crate) fn server(ctx: AccountContext) -> AccountServiceServer<AccountsGrpc> {
    AccountServiceServer::new(AccountsGrpc {
        ctx,
        resends: Resends::default(),
    })
}

/// The handler.
pub(crate) struct AccountsGrpc {
    /// What the account routes share.
    ctx: AccountContext,
    /// The requests of a new link to verify an email, for each IP address and each email.
    resends: Resends,
}

#[tonic::async_trait]
impl AccountService for AccountsGrpc {
    async fn sign_up(
        &self,
        request: Request<pb::SignUpRequest>,
    ) -> Result<Response<pb::SignUpResponse>, Status> {
        let headers = request.metadata().clone().into_headers();
        let request = request.into_inner();
        let input = SignUp {
            email: parse::field(request.email, "email")?,
            password: parse::field(request.password, "password")?,
            display_name: parse::field(request.display_name, "display_name")?,
            invitation: Some(request.invitation_token).filter(|token| !token.is_empty()),
            accepted_terms: request.accepted_terms_version,
            source: request
                .sign_up_source
                .and_then(|name| SignUpSource::from_name(&name)),
            headers,
        };
        service::sign_up(&self.ctx, input).await?;
        Ok(Response::new(pb::SignUpResponse {}))
    }

    async fn verify_email(
        &self,
        request: Request<pb::VerifyEmailRequest>,
    ) -> Result<Response<pb::VerifyEmailResponse>, Status> {
        let email = service::verify_email(&self.ctx, &request.into_inner().token).await?;
        Ok(Response::new(pb::VerifyEmailResponse { email }))
    }

    async fn resend_verification_email(
        &self,
        request: Request<pb::ResendVerificationEmailRequest>,
    ) -> Result<Response<pb::ResendVerificationEmailResponse>, Status> {
        // Refuse a request over the limit of its address or of its email.
        let client = Client::of_grpc(&request, self.ctx.settings.trust_forwarded);
        let email = parse::field(request.into_inner().email, "email")?;
        if !self.resends.allow(client.ip, &email) {
            let message = "too many requests of a new link, try again later";
            return Err(Status::resource_exhausted(message));
        }

        // Answer at once, and send the link in a task.
        verification::request_link(&self.ctx, email);
        Ok(Response::new(pb::ResendVerificationEmailResponse {}))
    }

    async fn sign_in(
        &self,
        request: Request<pb::SignInRequest>,
    ) -> Result<Response<pb::SignInResponse>, Status> {
        // Check the identifier and the password, and open a session.
        let client = Client::of_grpc(&request, self.ctx.settings.trust_forwarded);
        let request = request.into_inner();
        let (actor, opened) =
            service::sign_in(&self.ctx, request.identifier, request.password, &client).await?;

        // Sign the first token, and give the refresh token in the response or in a cookie.
        let token = self
            .ctx
            .gate
            .issue(&actor, Binding::Session(opened.session))
            .map_err(Error::from)?;
        let (refresh_token, set_cookie) = deliver(&self.ctx, opened, request.cookie);
        let mut response = Response::new(pb::SignInResponse {
            token: Some(to_proto(token)),
            refresh_token,
        });
        if let Some(value) = set_cookie {
            response.metadata_mut().insert("set-cookie", value);
        }
        Ok(response)
    }

    async fn request_password_reset(
        &self,
        request: Request<pb::RequestPasswordResetRequest>,
    ) -> Result<Response<pb::RequestPasswordResetResponse>, Status> {
        let client = Client::of_grpc(&request, self.ctx.settings.trust_forwarded);
        let email = parse::field(request.into_inner().email, "email")?;
        reset::request_reset(&self.ctx, email, client);
        Ok(Response::new(pb::RequestPasswordResetResponse {}))
    }

    async fn reset_password(
        &self,
        request: Request<pb::ResetPasswordRequest>,
    ) -> Result<Response<pb::ResetPasswordResponse>, Status> {
        let client = Client::of_grpc(&request, self.ctx.settings.trust_forwarded);
        let request = request.into_inner();
        let password = parse::field(request.password, "password")?;
        let email = reset::reset_password(&self.ctx, &request.token, password, &client).await?;
        Ok(Response::new(pb::ResetPasswordResponse { email }))
    }

    async fn list_sign_in_methods(
        &self,
        _request: Request<pb::ListSignInMethodsRequest>,
    ) -> Result<Response<pb::ListSignInMethodsResponse>, Status> {
        let providers = providers::list_enabled(&self.ctx.pool).await?;
        Ok(Response::new(pb::ListSignInMethodsResponse {
            providers: providers
                .into_iter()
                .map(|provider| pb::SignInProvider {
                    slug: provider.slug,
                    display_name: provider.display_name,
                    kind: provider.kind,
                })
                .collect(),
            sign_up_mode: self.ctx.settings.sign_up_mode.as_str().to_owned(),
            mail_sender: self
                .ctx
                .mailer
                .sender()
                .unwrap_or_else(|| self.ctx.settings.mail_sender.clone()),
        }))
    }

    async fn get_pending_link(
        &self,
        request: Request<pb::GetPendingLinkRequest>,
    ) -> Result<Response<pb::GetPendingLinkResponse>, Status> {
        let token = pending::token_of(&self.ctx, request.metadata())?;
        let view = pending::read(&self.ctx, &token).await?;
        Ok(Response::new(pb::GetPendingLinkResponse {
            provider_name: view.provider_name,
            email: view.email,
            display_name: view.display_name,
        }))
    }

    async fn link_pending_identity(
        &self,
        request: Request<pb::LinkPendingIdentityRequest>,
    ) -> Result<Response<pb::LinkPendingIdentityResponse>, Status> {
        // Read the token of the cookie, then link with the password.
        let token = pending::token_of(&self.ctx, request.metadata())?;
        let client = Client::of_grpc(&request, self.ctx.settings.trust_forwarded);
        let password = request.into_inner().password;
        let done = pending::link_with_password(&self.ctx, &token, password, &client).await?;

        // The session goes in its cookie, and the cookie of the link ends.
        let (_, session) = deliver(&self.ctx, done.opened, true);
        let clear = cookie::clear(cookie::PENDING, self.ctx.settings.secure_cookies());
        let mut response = Response::new(pb::LinkPendingIdentityResponse {
            return_to: done.return_to,
        });
        let cookies = session
            .into_iter()
            .chain(MetadataValue::try_from(clear).ok());
        for value in cookies {
            response.metadata_mut().append("set-cookie", value);
        }
        Ok(response)
    }
}

/// Returns `true` if the origin of a request is a web origin of the settings. A route that reads a
/// cookie needs it, so another site cannot use the cookie.
pub(crate) fn cookie_origin_is_allowed(ctx: &AccountContext, metadata: &MetadataMap) -> bool {
    let origin = metadata.get("origin").and_then(|value| value.to_str().ok());
    origin.is_some_and(|origin| ctx.settings.is_web_origin(origin))
}

/// Gives a refresh token to a client: in the response, or in the session cookie of a browser.
/// Returns the text for the response, and the `set-cookie` value.
pub(crate) fn deliver(
    ctx: &AccountContext,
    opened: Opened,
    cookie: bool,
) -> (String, Option<MetadataValue<tonic::metadata::Ascii>>) {
    if !cookie {
        return (opened.refresh, None);
    }
    let secure = ctx.settings.secure_cookies();
    let value = cookie::set(
        cookie::SESSION,
        &opened.refresh,
        ctx.settings.session_ttl,
        secure,
    );
    (String::new(), MetadataValue::try_from(value).ok())
}

/// Makes the proto of a token.
pub(crate) fn to_proto(token: IssuedToken) -> PbToken {
    PbToken {
        value: token.value,
        expires_at: Some(parse::timestamp(token.expires_at)),
    }
}
