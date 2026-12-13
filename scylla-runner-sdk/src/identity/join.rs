//! The join of an App: the runner makes its key pair and sends the public key with the code, and
//! a first start joins when it has a code and no file.

use std::path::Path;

use scylla_proto::auth::v1::token_service_client::TokenServiceClient;
use scylla_proto::auth::v1::JoinAppRequest;
use tonic::Code;

use super::{connect, keys};
use crate::config::RunnerConfig;
use crate::runner::RunnerError;

/// The reason of a code that the server does not take.
const BAD_CODE: &str =
    "the join code is wrong, used or expired. Make a new code on the page of the runner.";

/// Joins the App of a join code, and returns the file to keep. The private key stays on this
/// machine, and the key gets the name of the machine.
pub async fn join(url: &str, code: &str) -> Result<RunnerConfig, RunnerError> {
    let key = keys::new_key();
    let request = JoinAppRequest {
        join_code: code.trim().to_owned(),
        public_key: key.verifying_key().to_bytes().to_vec(),
        label: crate::stream::hostname().unwrap_or_default(),
    };
    let channel = connect(url).await?;
    let response = TokenServiceClient::new(channel)
        .join_app(request)
        .await
        .map_err(|status| match status.code() {
            Code::Unauthenticated => RunnerError::Refused(BAD_CODE.to_owned()),
            _ => RunnerError::of_status(&status),
        })?
        .into_inner();
    let text = |id: Option<scylla_proto::common::v1::Id>| id.map(|id| id.value).unwrap_or_default();
    Ok(RunnerConfig {
        url: url.trim_end_matches('/').to_owned(),
        app_id: text(response.app_id),
        key_id: text(response.key_id),
        private_key: hex::encode(key.to_bytes()),
    })
}

/// Joins the App of a join code, and writes the file at `path`. A join uses the code, so this
/// first checks that the file can be written.
pub async fn join_and_save(
    path: &Path,
    url: &str,
    code: &str,
) -> Result<RunnerConfig, RunnerError> {
    RunnerConfig::check_writable(path)?;
    let config = join(url, code).await?;
    config.save(path)?;
    Ok(config)
}

/// Reads the file of the runner at `path`. When it does not exist and `join_with` has the URL of the
/// server and a join code, joins first and writes the file. Returns `true` with the file of a
/// new join.
pub async fn load_or_join(
    path: &Path,
    join_with: Option<(&str, &str)>,
) -> Result<(RunnerConfig, bool), RunnerError> {
    match join_with {
        Some((url, code)) if !path.exists() => Ok((join_and_save(path, url, code).await?, true)),
        _ => Ok((RunnerConfig::load(path)?, false)),
    }
}
