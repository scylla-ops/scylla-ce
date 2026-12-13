//! The rules of the builder against the rules of the server: the same examples of program
//! names, versions and labels pass or fail on both sides. A panic in a hook name or in the
//! container runtime of an executor fails the build.

use scylla_domain::identity::runners::{Host, RunnerLabel, RunnerLabels};
use scylla_runner_sdk::{
    BoxFuture, Context, Error, Executor, Hook, Job, Runner, RunnerError, Session,
};

/// Makes a host of the server with this version.
fn host(version: &str) -> Host {
    Host {
        version: version.to_owned(),
        os: "linux".to_owned(),
        arch: "x86_64".to_owned(),
        hostname: "build-1".to_owned(),
        cpu_count: 1,
        memory_bytes: 1,
        capacity: 1,
        container_runtime: None,
        features: Vec::new(),
        protocol: 2,
        build: None,
        started_at: None,
        program: None,
        program_version: None,
        suggested_labels: Vec::new(),
    }
}

/// The builder and the server agree on each text example. The builder also refuses an empty
/// text, which the server takes as no value.
#[test]
fn build_agrees_with_the_server_on_texts() {
    // given
    let long = "a".repeat(100);
    let too_long = "a".repeat(101);
    let wide = "é".repeat(100);
    let texts = [
        "acme-runner",
        "  1.2.0  ",
        long.as_str(),
        too_long.as_str(),
        wide.as_str(),
        "two\nlines",
        "tab\there",
        "bell\u{7}",
    ];

    // when
    let sides: Vec<_> = texts
        .iter()
        .map(|text| {
            let program = Runner::builder().program(*text, "1.0.0").build().is_ok();
            let version = Runner::builder().program("acme", *text).build().is_ok();
            let server = Host::parse(host(text)).is_ok();
            (program, version, server)
        })
        .collect();

    // then
    for (text, (program, version, server)) in texts.iter().zip(sides) {
        assert_eq!((program, version), (server, server), "{text:?}");
    }
    let empty = Runner::builder().program(" ", "1.0.0").build();
    assert!(matches!(empty, Err(RunnerError::Invalid(_))));
}

/// The builder and the server agree on each label example, and on the lists of labels.
#[test]
fn build_agrees_with_the_server_on_labels() {
    // given
    let long = "a".repeat(32);
    let too_long = "a".repeat(33);
    let labels = [
        "gpu",
        " deploy ",
        "x86_64",
        "v1.2-rc",
        "9lives",
        long.as_str(),
        too_long.as_str(),
        "",
        "-gpu",
        ".gpu",
        "GPU",
        "gpu box",
        "café",
    ];
    let many: Vec<String> = (0..17).map(|n| format!("l{n}")).collect();
    let lists = [
        vec!["gpu".to_owned(), "deploy".to_owned()],
        vec!["gpu".to_owned(), " gpu ".to_owned()],
        many[..16].to_vec(),
        many.clone(),
    ];

    // when
    let one = |label: &str| Runner::builder().suggest_label(label).build().is_ok();
    let all = |list: &[String]| {
        let builder = list.iter().fold(Runner::builder(), |builder, label| {
            builder.suggest_label(label)
        });
        builder.build().is_ok()
    };

    // then
    for label in labels {
        assert_eq!(one(label), RunnerLabel::parse(label).is_ok(), "{label:?}");
    }
    for list in lists {
        let server = RunnerLabels::parse(list.clone()).is_ok();
        assert_eq!(all(&list), server, "{list:?}");
    }
}

/// A hook whose name panics.
struct Nameless;

impl Hook for Nameless {
    fn name(&self) -> &str {
        panic!("no name")
    }
}

/// An executor whose container runtime panics.
struct NoRuntime;

impl Executor for NoRuntime {
    fn container_runtime(&self) -> Option<&str> {
        panic!("no runtime")
    }

    fn open<'a>(
        &'a self,
        _job: &'a Job,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        Box::pin(async { Err("no session".into()) })
    }
}

/// A panic in the name of a hook or in the container runtime of an executor makes the build
/// return an error.
#[test]
fn build_fails_on_a_panic_in_a_name_or_a_runtime() {
    // given
    let hook = Runner::builder().hook(Nameless);
    let executor = Runner::builder().executor(NoRuntime);

    // when
    let built = [hook.build(), executor.build()];

    // then
    for built in built {
        assert!(matches!(built, Err(RunnerError::Invalid(_))));
    }
}
