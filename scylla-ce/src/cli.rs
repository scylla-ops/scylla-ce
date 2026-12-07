//! The command line of the `scylla-ce` binary.

use clap::{CommandFactory, FromArgMatches};
use scylla_core::cli::Cli;

/// The command line of the core settings, under the name and the text of this binary. Without
/// them, clap takes the name of the crate of `Cli` (`scylla-core` in `--version`) and the comment
/// of `Cli` (the first line of `--help`).
pub fn command() -> clap::Command {
    Cli::command()
        .name(env!("CARGO_PKG_NAME"))
        .about("The server of Scylla, Community edition")
}

/// Reads the command line of the process. On an error, on `--help` and on `--version`, prints the
/// text of clap and stops the process.
pub fn parse() -> Cli {
    let matches = command().get_matches();
    Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit())
}

#[cfg(test)]
mod tests {
    use super::command;

    /// `--version` gives the name of the binary and the version of the build.
    #[test]
    fn version_has_the_name_of_the_binary() {
        // given
        let command = command();

        // when
        let version = command.render_version();

        // then
        assert_eq!(
            version,
            format!("scylla-ce {}\n", scylla_proto::version::text())
        );
    }

    /// The first line of `--help` tells what the binary is.
    #[test]
    fn help_tells_what_the_binary_is() {
        // given
        let mut command = command();

        // when
        let help = command.render_help().to_string();

        // then
        assert!(
            help.starts_with("The server of Scylla, Community edition\n"),
            "{help}"
        );
    }
}
