//! The join of an App: the runner makes its key pair and sends the public key with the code, and
//! a first start joins when it has a code and no file.

use std::path::Path;

use scylla_proto::auth::v1::token_service_client::TokenServiceClient;
use scylla_proto::auth::v1::JoinAppRequest;
use tonic::Code;

use super::{answer_in_time, connect, keys};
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
    let mut client = TokenServiceClient::new(connect(url).await?);
    let response = answer_in_time("the join", client.join_app(request))
        .await?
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::fake::{self, Answer, Call};

    /// Joins with a fake server that gives this answer, and returns the error of the join.
    async fn error_of(answer: Answer) -> RunnerError {
        let fake = fake::start(&[(Call::Join, answer)]);
        join(&fake.url, "code").await.unwrap_err()
    }

    /// The refusal of a proxy is a connection failure: it does not tell that the code is wrong.
    #[tokio::test]
    async fn join_with_the_refusal_of_a_proxy_is_a_connection_failure() {
        for status in [401, 403] {
            // given
            let answer = Answer::Plain(status);

            // when
            let error = error_of(answer).await;

            // then
            let RunnerError::Connection(text) = &error else {
                panic!("{error:?}");
            };
            assert!(text.contains(&format!("HTTP {status}")), "{text}");
            assert_eq!(error.exit_code(), 1);
        }
    }

    /// A join with no answer ends at the limit.
    #[tokio::test]
    async fn join_with_no_answer_ends_at_the_limit() {
        // given
        let mut fake = fake::start(&[(Call::Join, Answer::Silence)]);
        let url = fake.url.clone();

        // when
        let ended = fake::pause_after(fake.reached(Call::Join), join(&url, "code")).await;

        // then
        let Err(RunnerError::Connection(text)) = &ended else {
            panic!("{ended:?}");
        };
        assert_eq!(text, "the join: no answer in 20 seconds");
    }

    /// The refusal of the server tells that the code is wrong.
    #[tokio::test]
    async fn join_with_a_code_that_the_server_refuses_tells_it() {
        // given
        let answer = Answer::Refusal(200, Code::Unauthenticated);

        // when
        let error = error_of(answer).await;

        // then
        assert!(
            matches!(&error, RunnerError::Refused(text) if text == BAD_CODE),
            "{error:?}"
        );
    }
}
