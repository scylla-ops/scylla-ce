//! The errors of the runner.

use tonic_types::StatusExt;

/// The reason of the refusal of a disabled App.
const APP_DISABLED: &str = "APP_DISABLED";

/// The exit code of a refusal for good. A service does not start the runner again after it.
const REFUSED_EXIT: u8 = 78;

/// An error that stops the runner, or one stream of it.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RunnerError {
    /// The server refuses the runner for good: a revoked key, a deleted App, or an App that does
    /// not run jobs. The runner stops.
    #[error("the server refuses the runner: {0}")]
    Refused(String),
    /// An admin disabled the App. The runner stops its jobs, and connects again until an admin
    /// enables the App.
    #[error("the app is disabled: {0}")]
    Disabled(String),
    /// The server or the network failed. The runner connects again.
    #[error("the connection failed: {0}")]
    Connection(String),
    /// The file of the runner cannot be read or written.
    #[error("the file of the runner: {0}")]
    File(String),
    /// The system refuses a need of the process: its runtime, its log file, or the service
    /// control manager.
    #[error("the system: {0}")]
    System(String),
    /// The builder refuses the program, its version or a suggested label.
    #[error("the runner is not valid: {0}")]
    Invalid(String),
}

impl RunnerError {
    /// The exit code of the process for this error.
    pub fn exit_code(&self) -> u8 {
        if matches!(self, Self::Refused(_)) {
            REFUSED_EXIT
        } else {
            1
        }
    }

    /// Sorts a status of the server: a refusal for good, a disabled App, or a failure to try
    /// again.
    pub(crate) fn of_status(status: &tonic::Status) -> Self {
        use tonic::Code;
        let text = format!("{:?}: {}", status.code(), status.message());
        let reason = status.get_details_error_info().map(|info| info.reason);
        match status.code() {
            Code::FailedPrecondition if reason.as_deref() == Some(APP_DISABLED) => {
                Self::Disabled(text)
            }
            Code::Unauthenticated
            | Code::PermissionDenied
            | Code::FailedPrecondition
            | Code::NotFound
            | Code::InvalidArgument => Self::Refused(text),
            _ => Self::Connection(text),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use tonic::{Code, Status};
    use tonic_types::{ErrorDetails, StatusExt};

    use super::{RunnerError, APP_DISABLED};

    /// Returns a status with an `ErrorInfo` of a reason.
    fn refusal(code: Code, reason: &str) -> Status {
        let details = ErrorDetails::with_error_info(reason, "scylla", HashMap::new());
        Status::with_error_details(code, "refused", details)
    }

    /// A disabled App waits, another refusal stops the runner, and a failure tries again.
    #[test]
    fn a_disabled_app_waits_and_a_refusal_stops() {
        // given
        let disabled = refusal(Code::FailedPrecondition, APP_DISABLED);
        let not_a_runner = refusal(Code::FailedPrecondition, "NOT_A_RUNNER");
        let unavailable = Status::unavailable("down");

        // when
        let sorted =
            [disabled, not_a_runner, unavailable].map(|status| RunnerError::of_status(&status));

        // then
        assert!(
            matches!(sorted[0], RunnerError::Disabled(_)),
            "{:?}",
            sorted[0]
        );
        assert!(
            matches!(sorted[1], RunnerError::Refused(_)),
            "{:?}",
            sorted[1]
        );
        assert!(
            matches!(sorted[2], RunnerError::Connection(_)),
            "{:?}",
            sorted[2]
        );
    }

    /// A refusal for good has its own exit code, so that a service does not start it again.
    #[test]
    fn only_a_refusal_exits_with_78() {
        // given
        let refused = RunnerError::Refused("revoked".to_owned());
        let failed = RunnerError::Connection("down".to_owned());

        // when
        let codes = [refused.exit_code(), failed.exit_code()];

        // then
        assert_eq!(codes, [78, 1]);
    }
}
