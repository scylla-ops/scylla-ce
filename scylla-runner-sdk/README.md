# scylla-runner-sdk

Use this library to build a runner of [Scylla](https://github.com/scylla-ops/scylla-ce) CI/CD. A runner joins an App of a workspace, keeps a stream open with the server, and runs the jobs that the server gives it. The official runner, `scylla-runner`, uses this library with no hook and the default executor. A runner of your own can add:

- **Hooks:** code before and after a job, and before and after each run node.
- **An executor:** code that runs the attempts of the run nodes, in place of a process or a container on the machine.

The library keeps the protocol, the join, the checkout, the order of the nodes, the retries, the timeouts, the events and the logs. Your code adds only its part.

## Quick start

Add the library to a binary crate:

```toml
[dependencies]
scylla-runner-sdk = "0.8"
```

Write the `main` function:

```rust,no_run
use std::process::ExitCode;

use scylla_runner_sdk::{Hook, Runner};

struct Acme;

impl Hook for Acme {}

fn main() -> ExitCode {
    Runner::builder()
        .program("acme-runner", env!("CARGO_PKG_VERSION"))
        .suggest_label("acme")
        .hook(Acme)
        .main()
}
```

`main()` gives the full command line of the official runner:

- `join <url> <code>` makes a key pair, joins the App of the join code, and writes the file of the runner. `--force` replaces the file.
- `run` connects to the server and runs the jobs until a stop. Its options are `--workspace-root`, `--capacity`, `--container-runtime`, `--keep-workspace`, `--url` and `--join-code`, with the variables `SCYLLA_RUNNER_WORKSPACE_ROOT`, `SCYLLA_RUNNER_CAPACITY`, `SCYLLA_RUNNER_CONTAINER_RUNTIME`, `SCYLLA_RUNNER_KEEP_WORKSPACE`, `SCYLLA_URL` and `SCYLLA_JOIN_CODE`. On Windows, `--service` runs the runner as a Windows service.
- `--config` (`SCYLLA_RUNNER_CONFIG`) is the file of the runner. `--protocol` prints the runner protocol and stops.
- The exit code is 0 after a stop, 2 for a bad command line, 78 when the server refuses the runner for good, and 1 for each other error. An HTTP error of a proxy in front of the server is not a refusal of the server: `run` connects again, and `join` fails with the code 1.

Then join and run, as with the official runner:

```sh
acme-runner join https://scylla.example.com <join code>
acme-runner run --capacity 2
```

The builder checks the program name, its version and the labels before the runner connects. It uses the rules of the server. A name and a version are trimmed, not empty, and have at most 100 characters and no control character. A label has 1 to 32 characters of `a-z`, `0-9`, `.`, `_` and `-`, with a letter or a digit first. A runner suggests at most 16 labels, each one time. With no `program()` call, the program is `scylla-runner`. With no executor, the runner uses `LocalExecutor`. With no hook, the runner has none.

### A runner with no command line

Build the runner and call `run` with the file of the runner, the settings and a stop future:

```rust
use std::path::Path;

use scylla_runner_sdk::{load_or_join, Runner, RunnerError, Settings};

async fn serve() -> Result<(), RunnerError> {
    let runner = Runner::builder()
        .program("acme-runner", "1.0.0")
        .build()?;
    let (config, _joined) = load_or_join(Path::new("runner.json"), None).await?;
    let mut settings = Settings::new("work");
    settings.capacity = 2;
    runner.run(config, settings, std::future::pending()).await
}
```

`run` returns when the stop future ends, or when the server refuses the runner for good. The jobs keep running while the runner connects again.

## Hooks

A hook implements `Hook`. Each method has a default body that does nothing, so a hook implements only the methods that it needs. Each method takes `&self`, because the nodes of a job run at the same time. With a capacity of more than 1, a hook gets the calls of several jobs at the same time.

| Method | When it runs | What it can do |
|---|---|---|
| `before_job` | After the checkout, before the session of the job opens | Fail the job |
| `before_node` | One time before the first attempt of a run node | Change the step, the variables, the work folder, the image and the timeout. Fail the node |
| `after_node` | One time after the last attempt of a run node | Change the outcome in the two directions |
| `after_job` | One time after the session of the job closes | Fail a job that completed |

`name()` gives the name of the hook in the reason of a failure. The default is the name of the type.

This hook gives each node a token as a masked variable, and writes a line at the start of each job:

```rust
use scylla_runner_sdk::{BoxFuture, Context, EnvVar, Error, Hook, Job, Node, Runner};

struct Vault;

impl Hook for Vault {
    fn name(&self) -> &str {
        "vault"
    }

    fn before_job<'a>(&'a self, job: &'a Job, cx: &'a Context) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            cx.log.stdout(&format!("the job {} starts", job.id)).await;
            Ok(())
        })
    }

    fn before_node<'a>(
        &'a self,
        _job: &'a Job,
        node: &'a mut Node,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let token = std::env::var("VAULT_TOKEN").unwrap_or_default();
            node.env.push(EnvVar::new("VAULT_TOKEN", token, true));
            Ok(())
        })
    }
}

let runner = Runner::builder()
    .program("vault-runner", "1.0.0")
    .hook(Vault)
    .build()
    .expect("a valid runner");
```

A run node is a node with a program or a script. A switch and a merge have no hook call. A skipped node has no hook call. Code that must run at each attempt goes in an executor that wraps another executor.

## The executor

An executor implements `Executor`. It opens one session for each job. The session runs one attempt of a node at a time, writes the lines of the attempt, and returns its exit.

- `container_runtime()` gives the name of the container runtime, for example `docker`, or `None`. The hello sends it to the server. The server gives a job with a container only to a runner with a container runtime. The default is `None`.
- `open()` opens the session of a job. The session gets the job: its ids and its local work folder with the code.
- `Session::run()` runs one attempt. The attempt holds the node after the hooks, the attempt number from 1, a unique name (`scylla-<job>-<node>-<number>`), and the variables. An error is a failed attempt. The exit code 0 is a success.
- `Session::close()` closes the session after the last node. The default does nothing.
- `remove_workspace()` deletes the local work folder after the job, unless `--keep-workspace`. The default deletes the folder.

This executor runs no process. It writes the script of each node to the log, and completes each attempt:

```rust
use scylla_runner_sdk::{
    Attempt, BoxFuture, Context, Error, Executor, Exit, Job, Runner, Session, Step,
};

struct Echo;

impl Executor for Echo {
    fn open<'a>(
        &'a self,
        _job: &'a Job,
        _cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        Box::pin(async { Ok(Box::new(EchoSession) as Box<dyn Session>) })
    }
}

struct EchoSession;

impl Session for EchoSession {
    fn run<'a>(&'a self, attempt: &'a Attempt, cx: &'a Context) -> BoxFuture<'a, Result<Exit, Error>> {
        Box::pin(async move {
            if let Step::Script { source, .. } = &attempt.node.step {
                cx.log.stdout(source).await;
            }
            Ok(Exit::with_code(0))
        })
    }
}

let runner = Runner::builder()
    .program("echo-runner", "1.0.0")
    .executor(Echo)
    .build()
    .expect("a valid runner");
```

### The variables

The attempt has the base variables first: `CI`, `SCYLLA_JOB_ID`, `SCYLLA_NODE_ID`, `SCYLLA_PIPELINE_ID` and `SCYLLA_PROJECT_ID`. A node with an open `error` need also gets `SCYLLA_ERROR`. Then the attempt has the variables of the node. A later variable wins. The executor adds the variables of its platform, for example `PATH`, `HOME` and `SCYLLA_OUTPUT`.

### The output file

After an attempt, the output file of the node must be in `.scylla/out/<node>` of the local work folder. The file has one `KEY=value` on each line, at most 64 KiB. A switch reads it there. `LocalExecutor` gives the path in `SCYLLA_OUTPUT`, and empties the file at the start of each attempt. A remote executor copies the file back to the local work folder.

### LocalExecutor

`LocalExecutor` is the executor of the official runner. It runs each attempt as a process on the machine, with a clean environment and a stop of its whole process group, or as a container with `docker run` or `podman run`. To add code around it, wrap it. `executor_with` gives the `LocalExecutor` of the runner. Under `main()`, it has the container runtime of `--container-runtime`. Under `build()`, it has no container runtime. The runtime program gets the variables of a container node, so `LocalExecutor` refuses a container node that sets a name that the runtime program reads, on each platform and with no regard to case: `PATH`, `HOME`, `TMPDIR`, `GCONV_PATH`, `GODEBUG`, `SSL_CERT_FILE`, `SSL_CERT_DIR`, `REGISTRY_AUTH_FILE`, `REGISTRIES_CONFIG_PATH`, `NOTIFY_SOCKET`, `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY`, `ALL_PROXY`, `SYSTEMROOT`, `WINDIR`, `COMSPEC`, `PATHEXT`, `TEMP`, `TMP`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `PROGRAMDATA`, `PROGRAMFILES`, `PROGRAMFILES(X86)`, `PROGRAMW6432` and `ALLUSERSPROFILE`, and each name that starts with `LD_`, `DYLD_`, `DOCKER_`, `CONTAINER_`, `CONTAINERS_`, `_CONTAINERS_`, `PODMAN_`, `BUILDAH_`, `XDG_`, `STORAGE_`, `LISTEN_`, `DBUS_`, `OTEL_` or `=`.

```rust
use scylla_runner_sdk::{BoxFuture, Context, Error, Executor, Job, LocalExecutor, Runner, Session};

struct Told(LocalExecutor);

impl Executor for Told {
    fn container_runtime(&self) -> Option<&str> {
        self.0.container_runtime()
    }

    fn open<'a>(
        &'a self,
        job: &'a Job,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        Box::pin(async move {
            cx.log.stdout("the session opens").await;
            self.0.open(job, cx).await
        })
    }

    fn remove_workspace<'a>(&'a self, job: &'a Job) -> BoxFuture<'a, Result<(), Error>> {
        self.0.remove_workspace(job)
    }
}

let runner = Runner::builder()
    .program("told-runner", "1.0.0")
    .executor_with(Told)
    .build()
    .expect("a valid runner");
```

A wrapper forwards `container_runtime()` and `remove_workspace()`, so that the container jobs and the delete of the work folder stay the same. To add code at each attempt, also wrap the session, as [`examples/executor.rs`](https://github.com/scylla-ops/scylla-ce/blob/main/scylla-runner-sdk/examples/executor.rs) does.

### A remote executor

The checkout stays local. A remote executor mounts or copies the local work folder itself, and copies the output file back after each attempt. When a hook sets a container image and the executor has no container runtime, the attempt fails with the reason "the runner has no container runtime".

## The order of the calls

The life of a job:

1. The runner makes the work folder and sends `JOB_STARTED`.
2. The checkout runs. It stays local.
3. `before_job` of each hook runs, in the order of the registration.
4. The executor opens one session for the job.
5. The nodes run, in the order of their needs.
6. The session closes.
7. `after_job` of each hook runs, in the reverse order, with the outcome.
8. The runner sends `JOB_COMPLETED` or `JOB_FAILED`.
9. The runner deletes the work folder, unless `--keep-workspace`.

The life of a run node:

1. The runner sends `NODE_STARTED`.
2. `before_node` of each hook runs one time, in the order of the registration.
3. The session runs each attempt. The library keeps the retries, `NODE_RETRYING`, the timeout and the line "attempt N failed".
4. `after_node` of each hook runs one time, in the reverse order, with the outcome.
5. The runner sends `NODE_COMPLETED` or `NODE_FAILED`.

A job hook, and the open and the close of a session, write their lines on the log node `.runner`. A node hook and an attempt write their lines in the log of their node.

## The failure rules

- An error of `before_job`, or of the open of the session, fails the job. Each node is skipped (`NODE_SKIPPED`). The reason of `JOB_FAILED` names the hook or the executor.
- `after_job` runs one time for each job that sent `JOB_STARTED`, on each path: a failed checkout, a failed hook, a failed node, a cancel, a stop of the runner. An after-hook must not think that its before-hook ran.
- `after_job` can fail a job that completed. It cannot complete a job that failed. It cannot change a cancelled job: the runner sends no event after a cancel.
- An error of the close of the session goes to the logs. It does not change the outcome.
- An error of `before_node` fails the node with no attempt and no retry. An `error` need of another node takes this failure as each other failure.
- `after_node` runs one time for each run node that sent `NODE_STARTED`. It can change a failed node to completed, and a completed node to failed. An error of `after_node` fails the node. A stopped node stays stopped.
- A work folder that a hook sets outside the work folder of the job fails the node.
- A panic in a hook or in an executor fails its node or its job with a reason. The job leaves the set, and the runner continues to run.

## The stop rules

- Each call of a hook or of a session gets a `Stop` in its `Context`. Use `cx.stop.is_stopped()` or `cx.stop.wait()`.
- After a timeout, the failure of another node, a cancel or a stop of the runner, the call gets the stop signal. It then has 5 seconds to return. After 5 seconds, the library drops the call.
- The cleanup calls (`after_node`, the close of the session, `after_job`) also run after a cancel and at a stop of the runner. Each job has the cleanup limit for them: 10 seconds by default (`Settings::cleanup_limit`). At the limit, the library drops the calls and logs it.
- At a stop, the runner stops its jobs and waits for them for the cleanup limit.

## The masking

- Each line of a hook or of an executor goes through the masks of its node. A masked value shows as `***`.
- The masks of a node are the masked values of its variables after `before_node`. So a secret that a hook adds with `masked` set to `true` is masked.
- The masks of the node `.runner` are the masked values of each node of the job.
- `Debug` of an `EnvVar` shows `***` for a masked value.
- A line longer than 64 KiB is cut.

## The trust model

- A custom runner is a binary that its operator builds and runs. It gets the values of the secrets of its jobs, as the official runner does.
- The server cannot prove which program a runner runs. The program name is a claim. The server and the web app show it, but it never gives access and never places a job.
- A suggested label never places a job. The web app shows it to the admins, and an admin adds it to the labels of the App. Only the labels that the admins give, and the automatic labels of the host, place the jobs.
- The access does not change: the runner role of the App and the labels of the admins.

## The stability rule

The library has the version of the Scylla server that it comes with. A patch version or a minor version only adds to the API: a new type, a new method of a trait with a default body, a new field of a `#[non_exhaustive]` struct, a new variant of a `#[non_exhaustive]` enum. A break of the API waits for the next breaking version, and gets an entry in the changelog.

The public API has its own types. No type of `prost` or `tonic` is in it. Match a `#[non_exhaustive]` enum with a `_` arm.

A runner of an older library can connect to a newer server. The server gives it only the jobs that its features allow, and its log names the program to update.

## License

The Functional Source License 1.1, ALv2 Future License (`FSL-1.1-ALv2`). Each version becomes Apache-2.0 two years after its release. See [`LICENSE`](https://github.com/scylla-ops/scylla-ce/blob/main/LICENSE).
