//! Unit tests of the host of a runner: the protocol, the build, the program and the suggested
//! labels.

use super::host;
use crate::identity::runners::{
    Compatibility, Host, Unfit, CHECKOUT_PROTOCOL, CURRENT_RUNNER_PROTOCOL,
};
use crate::DomainError;

/// A runner older than the current protocol is outdated, and the current one is compatible.
#[test]
fn the_protocol_gives_the_compatibility() {
    // given
    let old = host(0, &[]);
    let current = host(CURRENT_RUNNER_PROTOCOL, &[Host::CHECKOUT]);

    // when
    let fits = [old.compatibility(), current.compatibility()];

    // then
    assert_eq!(fits, [Compatibility::Outdated, Compatibility::Compatible]);
}

/// An old runner with no checkout must be updated, and a new one needs git.
#[test]
fn the_protocol_tells_why_the_checkout_is_missing() {
    // given
    let old = host(0, &[]);
    let no_git = host(CHECKOUT_PROTOCOL, &[]);
    let ready = host(CHECKOUT_PROTOCOL, &[Host::CHECKOUT]);

    // when
    let gaps = [
        old.checkout_gap(),
        no_git.checkout_gap(),
        ready.checkout_gap(),
    ];

    // then
    assert_eq!(
        gaps,
        [Some(Unfit::UpdateRunner), Some(Unfit::InstallGit), None]
    );
    assert_eq!(old.missing_features(), ["checkout"]);
    assert!(ready.missing_features().is_empty());
}

/// An empty build gives none, and a build of two lines is refused.
#[test]
fn a_build_is_one_line() {
    // given
    let mut empty = host(2, &[]);
    empty.build = Some("  ".to_owned());
    let mut two_lines = host(2, &[]);
    two_lines.build = Some("a\nb".to_owned());

    // when
    let parsed = Host::parse(empty);
    let refused = Host::parse(two_lines);

    // then
    assert_eq!(parsed.map(|host| host.build), Ok(None));
    assert!(matches!(refused, Err(("build", DomainError::NotOneLine))));
}

/// A suggested label that comes two times is refused on the suggested labels.
#[test]
fn a_suggested_label_comes_one_time() {
    // given
    let mut twice = host(2, &[]);
    twice.suggested_labels = vec!["gpu".to_owned(), "gpu".to_owned()];

    // when
    let refused = Host::parse(twice);

    // then
    assert!(matches!(
        refused,
        Err(("suggested_labels", DomainError::Duplicate))
    ));
}

/// An empty or a blank program gives none.
#[test]
fn an_empty_program_gives_none() {
    // given
    let mut empty = host(2, &[]);
    empty.program = Some(String::new());
    let mut blank = host(2, &[]);
    blank.program = Some("  ".to_owned());

    // when
    let parsed = [Host::parse(empty), Host::parse(blank)];

    // then
    assert!(parsed
        .iter()
        .all(|host| matches!(host, Ok(Host { program: None, .. }))));
}
