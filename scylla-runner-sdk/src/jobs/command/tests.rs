//! Unit tests of the checks of a command: the image of a container, the work folder and the
//! names of the variables of a container.

use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(unix)]
use crate::extend::Shell;
use crate::extend::{Attempt, EnvVar, Job, Node, Step};

/// Makes a new folder of a job in the temporary folder, with its folder `.scylla`.
fn job_dir() -> PathBuf {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("the system gives random bytes");
    let dir = std::env::temp_dir().join(format!("scylla-command-{}", hex::encode(bytes)));
    std::fs::create_dir_all(dir.join(".scylla")).unwrap();
    dir
}

/// Makes an attempt of a node that runs `true` in a work folder, with an image or none.
fn attempt(working_dir: &Path, image: Option<&str>) -> Attempt {
    let node = Node {
        id: "build".to_owned(),
        step: Step::Program {
            argv: vec!["true".to_owned()],
        },
        env: Vec::new(),
        working_dir: working_dir.to_owned(),
        image: image.map(str::to_owned),
        timeout: Duration::from_secs(60),
    };
    Attempt {
        node,
        number: 1,
        name: "scylla-job-build-1".to_owned(),
        env: Vec::new(),
    }
}

/// Makes a job in a folder.
fn job(dir: &Path) -> Job {
    Job {
        id: "job".to_owned(),
        pipeline: "pipeline".to_owned(),
        project: "project".to_owned(),
        dir: dir.to_owned(),
        image: None,
    }
}

/// An image that starts with a dash is refused, so that the container runtime does not read it
/// as an option.
#[tokio::test]
async fn build_refuses_an_image_with_a_dash_first() {
    // given
    let dir = job_dir();
    let attempt = attempt(Path::new(""), Some("--privileged"));

    // when
    let built = super::build(&job(&dir), Some("docker"), &attempt).await;

    // then
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(built.err().as_deref(), Some("the image is not valid"));
}

/// A work folder that is a link to a folder out of the job is refused.
#[cfg(unix)]
#[tokio::test]
async fn build_refuses_a_work_folder_that_links_out_of_the_job() {
    // given
    let dir = job_dir();
    let outside = job_dir();
    std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
    let attempt = attempt(Path::new("link"), None);

    // when
    let built = super::build(&job(&dir), None, &attempt).await;

    // then
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
    assert_eq!(
        built.err().as_deref(),
        Some("the work folder is outside the folder of the job")
    );
}

/// A work folder under a link to a folder out of the job is refused before the runner makes it.
#[cfg(unix)]
#[tokio::test]
async fn build_makes_no_folder_out_of_the_job() {
    // given
    let dir = job_dir();
    let outside = job_dir();
    std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
    let attempt = attempt(Path::new("link/.ssh"), None);

    // when
    let built = super::build(&job(&dir), None, &attempt).await;

    // then
    let made = outside.join(".ssh").exists();
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
    assert_eq!(
        built.err().as_deref(),
        Some("the work folder is outside the folder of the job")
    );
    assert!(!made);
}

/// A link at the path of the script to a file out of the job leaves that file unchanged.
#[cfg(unix)]
#[tokio::test]
async fn build_writes_no_script_through_a_link() {
    // given
    let dir = job_dir();
    let outside = job_dir();
    let target = outside.join("authorized_keys");
    std::fs::write(&target, "keep").unwrap();
    std::os::unix::fs::symlink(&target, dir.join(".scylla/build.sh")).unwrap();
    let mut attempt = attempt(Path::new(""), None);
    attempt.node.step = Step::Script {
        shell: Shell::Sh,
        source: "echo hello".to_owned(),
    };

    // when
    let built = super::build(&job(&dir), None, &attempt).await;

    // then
    let kept = std::fs::read_to_string(&target).unwrap();
    let script = std::fs::read_to_string(dir.join(".scylla/build.sh")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
    assert!(built.is_ok());
    assert_eq!(kept, "keep");
    assert_eq!(script, "echo hello");
}

/// Builds the command of an attempt with one variable, with an image or none.
async fn build_with(name: &str, image: Option<&str>) -> Result<(), String> {
    let dir = job_dir();
    let mut attempt = attempt(Path::new(""), image);
    attempt.env.push(EnvVar::new(name, "value", false));
    let built = super::build(&job(&dir), Some("docker"), &attempt).await;
    std::fs::remove_dir_all(&dir).unwrap();
    built.map(drop)
}

/// A container node cannot set `PATH`, and the reason names the variable.
#[tokio::test]
async fn build_refuses_path_for_a_container() {
    // when
    let built = build_with("PATH", Some("alpine")).await;

    // then
    assert_eq!(
        built.err().as_deref(),
        Some("the variable PATH cannot go to a container: the container runtime reads it")
    );
}

/// A container node cannot set a name of the runtime in lower case, or a name with a refused
/// prefix.
#[tokio::test]
async fn build_refuses_runtime_names_for_a_container() {
    for name in [
        "docker_host",
        "LD_PRELOAD",
        "NOTIFY_SOCKET",
        "otel_exporter_otlp_endpoint",
    ] {
        // when
        let built = build_with(name, Some("alpine")).await;

        // then
        assert_eq!(
            built.err(),
            Some(format!(
                "the variable {name} cannot go to a container: the container runtime reads it"
            ))
        );
    }
}

/// A container node can set a name that the runtime does not read.
#[tokio::test]
async fn build_accepts_a_normal_name_for_a_container() {
    assert_eq!(build_with("ACME_REGION", Some("alpine")).await, Ok(()));
}

/// A process node can still set `PATH`.
#[tokio::test]
async fn build_accepts_path_for_a_process() {
    assert_eq!(build_with("PATH", None).await, Ok(()));
}
