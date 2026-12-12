//! Unit tests of the config helpers, and of the old names of the settings of the runner.

use clap::Parser;

use super::{redact, Config};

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

/// The old variables `SCYLLA_AGENT_*` still set the runner settings, and the new variables win
/// when both are set.
#[test]
fn the_old_variables_set_the_runner_settings_and_the_new_ones_win() {
    // given
    std::env::set_var("SCYLLA_AGENT_DOWNLOADS_URL", "https://old");
    std::env::set_var("SCYLLA_AGENT_IMAGE", "old:1");

    // when
    let old = runner_settings(&[]);
    std::env::set_var("SCYLLA_RUNNER_DOWNLOADS_URL", "https://new");
    std::env::set_var("SCYLLA_RUNNER_IMAGE", "new:1");
    let both = runner_settings(&[]);
    for name in [
        "SCYLLA_AGENT_DOWNLOADS_URL",
        "SCYLLA_AGENT_IMAGE",
        "SCYLLA_RUNNER_DOWNLOADS_URL",
        "SCYLLA_RUNNER_IMAGE",
    ] {
        std::env::remove_var(name);
    }

    // then
    assert_eq!(old, ("https://old".to_owned(), "old:1".to_owned()));
    assert_eq!(both, ("https://new".to_owned(), "new:1".to_owned()));
}
