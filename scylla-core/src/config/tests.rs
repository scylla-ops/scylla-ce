//! Unit tests of the config helpers, and of the old names of the settings of the runner.

use clap::Parser;

use super::{old_or, redact, Config};

/// The command line of a test, with the core settings.
#[derive(Parser)]
struct Cli {
    /// The core settings.
    #[command(flatten)]
    config: Config,
}

/// Parses the arguments `more` after a database URL, and returns the downloads URL and the image.
fn runner_settings(more: &[&str]) -> (String, String) {
    let args = ["scylla", "--database-url", "postgres://localhost/scylla"];
    let cli = Cli::try_parse_from(args.iter().chain(more)).unwrap();
    (cli.config.runner_downloads_url, cli.config.runner_image)
}

/// The log never shows the password of the database URL.
#[test]
fn redact_hides_the_password() {
    // given
    let url = "postgres://scylla:secret@localhost:55432/scylla";

    // when
    let shown = redact(url);

    // then
    assert_eq!(shown, "postgres://scylla:***@localhost:55432/scylla");
}

/// A URL with no password stays the same.
#[test]
fn redact_keeps_a_url_without_password() {
    // given
    let url = "postgres://localhost/scylla";

    // when
    let shown = redact(url);

    // then
    assert_eq!(shown, url);
}

/// The old flags `--agent-downloads-url` and `--agent-image` still set the runner settings.
#[test]
fn the_old_flags_set_the_runner_settings() {
    // given
    let old = [
        "--agent-downloads-url",
        "https://old",
        "--agent-image",
        "old:1",
    ];

    // when
    let settings = runner_settings(&old);

    // then
    assert_eq!(settings, ("https://old".to_owned(), "old:1".to_owned()));
}

/// An old variable gives the default of its setting. clap keeps a default for the whole process,
/// so the test reads the default function, with a name that no other test sets.
#[test]
fn an_old_variable_gives_the_default() {
    // given
    std::env::set_var("SCYLLA_AGENT_TEST_OLD_OR", "https://old");

    // when
    let set = old_or("SCYLLA_AGENT_TEST_OLD_OR", "https://default");
    let unset = old_or("SCYLLA_AGENT_TEST_UNSET", "https://default");
    std::env::remove_var("SCYLLA_AGENT_TEST_OLD_OR");

    // then
    assert_eq!(set, "https://old");
    assert_eq!(unset, "https://default");
}

/// The new variables `SCYLLA_RUNNER_*` win over the default, so they also win over an old variable.
#[test]
fn the_new_variables_set_the_runner_settings() {
    // given
    std::env::set_var("SCYLLA_RUNNER_DOWNLOADS_URL", "https://new");
    std::env::set_var("SCYLLA_RUNNER_IMAGE", "new:1");

    // when
    let settings = runner_settings(&[]);
    std::env::remove_var("SCYLLA_RUNNER_DOWNLOADS_URL");
    std::env::remove_var("SCYLLA_RUNNER_IMAGE");

    // then
    assert_eq!(settings, ("https://new".to_owned(), "new:1".to_owned()));
}
