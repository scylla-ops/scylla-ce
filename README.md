# Scylla: core and Community edition

The public repository of Scylla. It holds the core and the `scylla-ce` binary. The Enterprise edition is in a separate private repository (`scylla-ops/scylla-ee`) and adds its features through plugins. The protos are in `scylla-ops/scylla-protos`, a git submodule at `proto`: clone with `git clone --recurse-submodules`, or run `git submodule update --init` in a clone.

Users sign up or sign in with an identity provider, and work in workspaces with their projects and Apps (machine identities, and the runners that run jobs). The API is gRPC and gRPC-Web on one port. Access is zero trust: a short-lived Biscuit token on each request, and a SpiceDB permission check on each operation.

- `AGENT.md`: how to write code here (structure, access, comments, tests, protos, SQL).
- `DECISIONS.md`: why the code has its shape.

## Crates

```
scylla-ce ──▶ scylla-core ──▶ scylla-extension ──▶ scylla-domain ──▶ scylla-macros
                  │
                  └──────▶ scylla-proto
scylla-testkit (tests only) ──▶ scylla-core
scylla-runner ──▶ scylla-runner-sdk ──▶ scylla-proto
```

| Crate | Contents |
|---|---|
| `scylla-macros` | `authz!`: the permission model in the SpiceDB schema language |
| `scylla-domain` | pure types: `Id<T>` and its codec, the permission model, the platform, actors, users and handles, slugs, instance admins, workspaces, Apps and runners, projects and their secrets, pages |
| `scylla-extension` | the contract: `Edition`, `Plugin`, hooks, `Gate` |
| `scylla-proto` | generated code of `proto/`, the submodule `scylla-protos`, and the version text of a build (`version`), on crates.io |
| `scylla-ce` | the binary. It holds the build of `web/`, the submodule `scylla-web` |
| `scylla-core` | access (Biscuit, SpiceDB), features (accounts, instance admins, sessions, providers, invitations, workspaces, actors, Apps, runners, tokens, projects, secrets, grants, capabilities, the GitHub and GitLab integration), mails, logs, the clients of the Git providers, the guard against the public dev keys, server, CLI |
| `scylla-testkit` | starts the real server and gate in a test, one helper per core RPC, a capture of the log lines, a fake Git provider and the rows of the Git integration |
| `scylla-ce` | the Community edition binary |
| `scylla-runner-sdk` | the runner as a library, on crates.io: the builder, the hooks, the executor and `LocalExecutor`, the command line, the stream, the checkout of the code, the order of the nodes, the processes and the containers, the logs with the secrets masked. Depends on `scylla-proto` only |
| `scylla-runner` | the official runner binary: `join`, `run` and the Windows service, from `scylla-runner-sdk` with no hook |

## Access

| Step | How |
|---|---|
| A person signs up | `AccountService.SignUp` with an email and a password, then the link of the mail (`VerifyEmail`). The mode `SCYLLA_SIGN_UP_MODE` is `invite_only` by default: the link of an invitation is necessary. The first user is a user of `user create --admin`. |
| A person signs in | With an email or a handle and a password: `AccountService.SignIn`. In a browser with an identity provider: `/auth/<slug>/start`, then the session cookie, or a code on the page `sign-in-error` of the web app. The verified email of an account with a password goes to the page `sign-in-link`, where the password of the account links the identity (`LinkPendingIdentity`). A native client: `TokenService.ExchangeIdToken`. Each sign-in opens a session, and `TokenService.Refresh` gives new tokens. |
| An App signs in | An admin creates the App (or an App creator: the role `app_creator` of the workspace, which then manages its own Apps) in a workspace (`AppService.CreateApp`) and gets a one-time join code (15 minutes). The machine makes its Ed25519 key pair and sends the code and its public key: `TokenService.JoinApp`. Then each time it signs an assertion with its private key: `TokenService.ExchangeAppAssertion`. The token stops at once when its key is revoked (`RevokeAppKey`) or its App is deleted. Or an admin creates an API token (`AppService.CreateAppToken`, 7 to 365 days) and the program exchanges its secret `scya_...`: `TokenService.ExchangeApiToken`. Or a CI job of a CI identity of the App (`AppService.AddCiIdentity`) exchanges the ID token of its job: `TokenService.ExchangeCiToken`. |
| A program calls in JSON | `curl -X POST https://scylla.example.com/api/scylla.projects.v1.ProjectService/ListProjects -H "Authorization: Bearer scya_..." -d '{}'`: the gateway takes the proto3 JSON of a unary method and answers JSON, with the HTTP status of the gRPC code. A token, or the secret of an App or personal token, goes in `Authorization`. |
| A runner connects | An App created with `runner = true` opens `AgentService.OpenStream`, sends a hello with its host, and sends a new token on the stream before the expiry of the old one. `GetApp` and `ListApps` show if it is connected, its host, its last seen time and the number of jobs that it holds. `GetAgentStats` and `ListAgentStats` give the ends of its jobs for each of the last 30 days, and their run times. `GetAgentStats` also takes a period of at most one year since the creation of the runner. The runner tells its start, and sends the CPU use and the used memory of its machine each minute: `GetApp` and `ListApps` show the last sample, and `GetAgentMetrics` gives the samples of the last 7 days by hour, day or week. |
| Each request | `authorization: Bearer <biscuit>`. 10 minutes by default. A holder can attenuate it offline before it gives it to a step. The operation of a request is its gRPC method. |
| Each route | The permission of the route: the RPC name in snake case. An owner of the workspace and an instance admin pass with no SpiceDB call, and a custom role passes with one SQL query (decision 86). Else one SpiceDB call looks for a role on the object or on its workspace. |
| A share | `AccessService.Grant` and `Revoke`: a role (`admin`, `member`, `viewer` in a workspace, `admin`, `editor`, `viewer` on a project) for one actor. An App gets roles only in its own workspace. The role `owner` of a workspace also needs `manage_owners`, so only an owner or an instance admin changes it. `ListAccess` lists the roles of an object, and `CheckPermissions` tells a caller its permissions on an object. `InvitationService` invites an email into a workspace, and lists, revokes and sends again the open invitations. |
| A list | `ListWorkspaces` and `ListProjects` show only what the caller can see (SpiceDB reverse lookups for the roles). `workspace_id` filters the projects. |
| A change of a project | `ProjectService.UpdateProject`: the name and the description, for the editors of the project and the members of its workspace. |
| A pipeline | `PipelineService`: a graph of 1 to 256 nodes (a command or a script, an environment with literals and secrets of the project, a timeout, retries, a work folder, a process or a container). A switch opens ports from its cases, a merge joins branches, a need can name a port, and the port `error` takes the failure of a run node. `UpdatePipeline` needs the version that the client read, else `ABORTED`. `RunPipeline` makes a pending job with a snapshot of the nodes. `ListPipelineSummaries` gives the dashboard the pipelines of a workspace that the caller can see, with their recent jobs, their health and their triggers. |
| A dashboard layout | `DashboardService` in a workspace: a name, a visibility (private or workspace) and the widgets: a JSON text of at most 64 KiB with the version of its format, that the server keeps and does not read. `UpdateDashboard` needs the version that the client read, else `ABORTED`. A private layout is visible only to its creator, also for an instance admin. The creator changes and deletes its layout while it reads the dashboards of the workspace. `SetTeamDefaultDashboard` makes one shared layout the default of the workspace. The catalog cells are `dashboards.view`, `dashboards.create` and `dashboards.manage`. `ListAttentionItems` gives the open items that need a person ("Needs you"), of the kinds that the caller reads: a failed or orphaned job until a later job of its pipeline and branch completes, a failed fire or a missed time until the next good fire of its trigger, a runner that is not connected for more than 5 minutes, and a job that waits for an approval, for a person who can approve it. No person can dismiss an item. |
| An activity feed | `ActivityService.ListActivity` in a workspace: the ends of the jobs and the changes of the triggers, the secrets, the members, the Git connections and the runners, newest first, with pages and the count of the rows since a time (at most 100). A row shows only to a caller with the read permission of its area, on its project or on the workspace, and a caller with no role gets an empty list. A row holds a kind and its parameters, never the value of a secret. The server keeps a row for 30 days. |
| A job | A runner with the role `runner` in its workspace gets the oldest pending job on its stream, with the values of the secrets, while it holds fewer jobs than its capacity. A job with a container goes only to a runner with a container runtime. A job keeps the labels that its pipeline asks (`agent.labels`), and goes only to a runner with each of them: its automatic labels (`linux`, `macos`, `windows`, `x64`, `arm64`, `container`) or the labels that an admin gives with `AppService.SetAppLabels`. The runner sends the events and the logs back on the stream. `JobService` reads, cancels, deletes and runs again a job, lists the jobs, and follows the logs with `TailJobLogs`. `GetJobStats` gives the dashboard the figures of the jobs of a workspace that the caller can see for a period: the counts, the durations, the waits for a runner and the run time, by hour, day or week of the time zone of the workspace, by group, and for the previous period. A job of a runner that went away for 60 seconds ends as orphaned. |
| A trigger | `TriggerService`: a cron schedule (5 fields, in the time zone of the workspace) or a webhook, with inputs (literals, or JSON pointers into the body of a webhook) that each node gets. A fire starts a job as the runner of the triggers of the workspace. The webhook route `POST /webhooks/{id}` is public: the HMAC-SHA256 of the body with the secret of the trigger is the credential. A webhook can have conditions on a header or on a value of the body: a delivery that does not match them makes no job, and shows as skipped with the reason. The history keeps each fire and each cron time that the server missed for 30 days. `ListWorkspaceTriggers`, `ListTriggerFires` and `GetTriggerFireStats` give the dashboard the triggers of a workspace that the caller can see, with their next fires, their fires and their counts. |
| A secret | `SecretService` in a project: create, give a new value, delete, list the names in name order. No RPC returns a value. The server encrypts each value with `SCYLLA_SECRET_KEY` and the id of its secret. The admins of a project and of its workspace change the secrets, and its editors and the members of the workspace list them. |
| An account | `ProfileService`: the profile and the handle, a change of email with a link to the new email, the password, the identities, the sessions (with their IP address), and the deletion of the account. |
| The roles | `RoleService`: the catalog of the permissions, the built-in roles, and the custom roles of the instance or of a workspace. `AccessService.Grant` on the platform gives the roles of the whole instance. |
| The users of the instance | `UserAdminService`, for the instance admins and the roles that give its routes: list, read, create, change, disable, delete, reset link, sessions, and the instance admin right. The last active instance admin stays. |

A workspace contains the projects and the Apps, and has a unique slug for the URLs. Its admins rename it, and its owners delete it when it is empty. One user or more own it: they hold the built-in role Workspace owner, `AccessService.Grant` and `Revoke` change it, and the last owner stays. Each user has a personal workspace. Postgres holds the containers and the holders of this role (`workspace_id`, `workspace_owners`). SpiceDB holds only the roles that a person gives. A creation writes nothing to SpiceDB.

The permission model is Rust code. `authz!` declares a SpiceDB definition next to its type, and the compiler checks each name and each id. A route permission uses a group, and a role gives a group:

```rust
authz! {
    /// The roles on one project.
    definition project for Project {
        /// An actor that can do everything on this project.
        relation admin: Actor;
        /// The group of the routes that delete the project.
        permission delete = admin;
        /// The route `DeleteProject`, on one project.
        permission delete_project = delete;
    }

    /// The routes of the projects on their workspace.
    extend Workspace as ProjectHolder {
        /// The route `DeleteProject`, on each project of this workspace.
        permission delete_project = manage;
    }
}

gate.authorize(&caller, Project::DELETE_PROJECT.on(project_id).within(workspace)).await?;
app.grant(&[Project::ADMIN.of(project_id, carol)]).await;
```

A route that checks a group, or no permission, gets `PERMISSION_DENIED`. An edition adds a definition the same way, or adds to a core definition with `authz! { extend Project as ProjectAudit { ... } }`.

## Tools

Use the latest version of each tool:

```sh
cargo install sqlx-cli --locked --features sqlx-toml
```

Also Docker, Rust 1.94 or later, `just` and `protoc`. `grpcurl` is optional.

## One port

The server has one port for everything: the web app, gRPC, gRPC-Web, the JSON API, the browser routes and the webhooks. `just web` builds the web app in `web/dist`, and the next build of the binary holds it. Set `SCYLLA_WEB_DIR` to serve another build from a folder. A build with no `web/dist` serves the API only and tells it in a warning. Each answer of the web app has a `Content-Security-Policy` and `Referrer-Policy: strict-origin-when-cross-origin`. The policy lets the page load only from its own origin, with the inline scripts of `index.html` by their hash (the server reads the page at its start), inline styles, calls to `SCYLLA_API_URL`, and the images of the avatars: `avatars.githubusercontent.com` (or the server of `SCYLLA_GITHUB_WEB_URL` and its subdomain `avatars`), the server of `SCYLLA_GITLAB_URL` and `secure.gravatar.com`. A form goes only to the server and to `SCYLLA_GITHUB_WEB_URL` (the creation of the GitHub App).

To change the web app with hot reload, run the server with `just run` and Vite in `web/`, with `VITE_API_URL=http://127.0.0.1:3000` and `SCYLLA_CORS_ORIGINS`. This is for development only.

## Run

`.env` holds dev values only: the database URL, the SpiceDB key, a dev signing key, the SMTP of Mailpit and a dev key for the secrets. These keys are public: `serve` stops at start if one of them, or the public key of the dev signing key, is in use on a server that is not local (an address that is not a loopback address, a trusted proxy, or a URL that is not on a loopback address), and logs a warning on a local server.

```sh
just run                                   # Postgres, SpiceDB, Mailpit, migrations, schema, server on 127.0.0.1:3000
echo "$PASSWORD" | just user alice@example.com Alice   # an active user with its personal workspace
grpcurl -plaintext 127.0.0.1:3000 list    # the services, from the gRPC reflection
grpcurl -plaintext -d "{\"identifier\":\"alice@example.com\",\"password\":\"$PASSWORD\"}" \
  127.0.0.1:3000 scylla.accounts.v1.AccountService/SignIn
```

The answer has an access token and a refresh token. Mailpit shows the mails of the server at http://127.0.0.1:51080.

The dev setup has no identity provider: the tests use a fake one. To try a real one, add it with `provider add-oidc` or `provider add-github`, then open `http://127.0.0.1:3000/auth/<slug>/start` in a browser.

`scylla-ce --help` lists the commands and each setting with its environment variable and default.

| Command | What it does |
|---|---|
| `serve` | serves gRPC, gRPC-Web and the browser routes of the sign-in (the default) |
| `migrate` | applies the migrations and writes the SpiceDB schema, then stops |
| `user create --email <email> --name <name> [--handle <handle>] [--password-stdin] [--admin]` | creates an active user with its personal workspace, and prints its id; `--admin` makes it an instance admin |
| `user admin grant <id>`, `user admin revoke <id>` | gives or takes back the instance admin right; the last active admin stays |
| `provider add-oidc --slug <slug> --name <name> --issuer <url> --client-id <id> [--client-secret-stdin] [--allow-sign-up]` | adds or changes an OIDC provider |
| `provider add-github --slug <slug> --name <name> --client-id <id> [--allow-sign-up]` | adds or changes a GitHub provider; the client secret comes from stdin |
| `provider list`, `provider disable --slug <slug>` | lists the providers, turns one off |
| `secret keygen` | prints a new key for `SCYLLA_SECRET_KEY` |
| `token keygen` | prints a new signing key pair |
| `token create --actor <id>` | signs a token, for a first admin or an emergency |
| `token revoke <token>` | revokes a token and each token made from it |

## Run a runner

An admin creates an App with `runner = true` (`AppService.CreateApp`) and gives it the role `runner` of the workspace, or of some projects (`AccessService.Grant`). The server gives an install script. It downloads the runner, checks its SHA-256, joins the App with a temporary file, and only then changes the machine and starts the runner. A bad code leaves the machine as it was. `--url` is the address of the server for this machine, and `SCYLLA_API_URL` is the default.

```sh
# Linux: systemd, user scylla-runner, /var/lib/scylla-runner. It asks for the sudo password.
#   It adds scylla-runner to the group docker if this group exists (root rights). --container-runtime none skips it.
# macOS: a LaunchAgent of your user, ~/.scylla-runner, no sudo. It runs while you are signed in.
curl -fsSL https://scylla.example.com/install.sh | sh -s -- <join code> --url https://scylla.example.com --capacity 2
```

```powershell
# Windows, no admin rights: for your user only, in %LOCALAPPDATA%\scylla-runner, with the logs in runner.log. A task of your user starts it at each sign-in, with no window.
# Windows, PowerShell as administrator: the service ScyllaRunner, with the account NT SERVICE\ScyllaRunner. It starts with the machine.
& ([scriptblock]::Create((irm https://scylla.example.com/install.ps1))) -JoinCode <join code> -Url https://scylla.example.com -Capacity 2
```

```sh
# Docker, shell steps only: the first start joins, the volume keeps the file of the runner
docker run -d --name scylla-runner --restart unless-stopped -e SCYLLA_URL=https://scylla.example.com -e SCYLLA_JOIN_CODE=<join code> -v scylla-runner:/var/lib/scylla-agent ghcr.io/scylla-ops/scylla-runner:<version>
```

| Script option | What it does |
|---|---|
| `--url`, `-Url` | The address of the server for this machine. |
| `--capacity`, `-Capacity` | The largest number of jobs at the same time. The default is 1. |
| `--container-runtime`, `-ContainerRuntime` | `auto` (the default), `docker`, `podman`, or `none`. `auto` looks in the `PATH` at each start. On Linux with the service, each value other than `none` also adds the user `scylla-runner` to the group `docker` when this group exists. The group `docker` gives root rights on the machine, so use `none` to skip it. |
| `-CurrentUser` | Windows only. Installs the runner for your user with its task, also in PowerShell as administrator. |
| `--no-service`, `-NoService` | No sudo, no service and no task. All files are in `~/.scylla-runner` (`%LOCALAPPDATA%\scylla-runner` on Windows), and the script prints the command that runs the runner. |
| `--binary`, `-Binary` | Uses this binary and downloads nothing, for a build from source. It stops when the runner protocol of the binary (`scylla-runner --protocol`) is under the minimum of the server, and warns when it is under the current protocol. |
| `--update`, `-Update` | Needs no code. Replaces the binary, starts the runner again, and keeps the key. |
| `--uninstall`, `-Uninstall` | Removes the service, the binary, the folder and the user. On Windows, it removes the runner of your user with its task, and also the service in PowerShell as administrator. The key stays on the server until you revoke it or delete the runner. |
| `--force`, `-Force` | Makes a new key on a machine that joined before. With no `--force`, the script stops before any change. |

The runner does not update itself. It tells its runner protocol and the commit of its build in its hello. The server refuses a runner under its minimum protocol (`AGENT_TOO_OLD`), and a runner under the current protocol gets only the jobs that it can run. The runner then logs the command that updates it. The page of the runner shows its compatibility, its features, the missing features and the command. Decision 111 has the protocols that each server takes.

A runner has labels. Its host gives the automatic labels at each hello: the system (`linux`, `macos`, `windows`), the architecture (`x64`, `arm64`), and `container` with a container runtime. An admin of the workspace gives the other labels on the page of the runner (`AppService.SetAppLabels`): at most 16, each with 1 to 32 lower case letters, digits, dots, dashes or underscores, and a letter or a digit first. The runner cannot choose its labels. A pipeline asks labels in its settings, or with the key `agent` of its file, and only a runner with each of them gets its jobs:

```yaml
version: 1
agent:
  labels: [deploy, linux]
nodes:
  - id: deploy
    exec: [./deploy.sh]
```

A pipeline with no labels runs on any runner of its project. A job that no connected runner can take waits, and its page names the labels.

With Docker on Linux, the runner can also run container steps with the Docker of the host. The socket gives root rights on the host to each job, so use this only for pipelines that you trust. The folder has the same path on both sides, because the runner gives this path to the daemon:

```sh
sudo install -d -o 10001 -g 10001 -m 700 /var/lib/scylla-agent
docker run -d --name scylla-runner --restart unless-stopped --group-add "$(stat -c %g /var/run/docker.sock)" -e SCYLLA_URL=https://scylla.example.com -e SCYLLA_JOIN_CODE=<join code> -e SCYLLA_RUNNER_CONTAINER_RUNTIME=docker -v /var/run/docker.sock:/var/run/docker.sock -v /var/lib/scylla-agent:/var/lib/scylla-agent ghcr.io/scylla-ops/scylla-runner:<version>
```

In the image, `tini` is PID 1. It reaps the processes that the jobs leave, and it sends the stop signals to the runner. If your image starts `FROM` this image with a different `ENTRYPOINT`, keep `tini` in it, or run the container with `docker run --init` (`init: true` in Compose).

For a server on the same machine as Docker Desktop, the address is `http://host.docker.internal:3000`. On Linux, use `--network host` with `http://127.0.0.1:3000`.

A runner uses HTTP/2 and keeps one stream open. A reverse proxy in front of the server must send HTTP/2 to the server, and it needs a long read timeout. A certificate from a public authority or from an authority of the system works with no setting.

To build the runner from source, with Rust and `protoc`:

```sh
cargo install --git https://github.com/scylla-ops/scylla-ce --tag v<version> --locked scylla-runner
curl -fsSL https://scylla.example.com/install.sh | sh -s -- <join code> --url https://scylla.example.com --binary "$HOME/.cargo/bin/scylla-runner"
```

The scripts download from the release of the version of the server, or from `SCYLLA_RUNNER_DOWNLOADS_URL` (on the server, or on the machine for one install). The image is `SCYLLA_RUNNER_IMAGE` on the server, and the default is `ghcr.io/scylla-ops/scylla-runner:<version>`. The release workflow (`.github/workflows/release.yml`, at each tag `v*`) builds the archives, `SHA256SUMS` and the image. The runner was named the agent up to 0.7.7. The old names still work: the variables `SCYLLA_AGENT_*`, the server flags `--agent-downloads-url` and `--agent-image`, and the folder `~/.scylla-agent` or `/var/lib/scylla-agent` when the new folder does not exist. The new name wins when both are set. An update with the script replaces the old service, task or binary, and keeps the join. The image keeps its volume `/var/lib/scylla-agent`. By hand, on the machine of the runner. The default folder is `~/.scylla-runner`, and `/var/lib/scylla-runner` for root:

```sh
scylla-runner join https://scylla.example.com <join code>
scylla-runner run --capacity 2
```

On Windows, in PowerShell, the default folder is `%LOCALAPPDATA%\scylla-runner`, and a script step needs `sh` or `bash` in the `PATH` (for example the ones of Git for Windows):

```powershell
scylla-runner join https://scylla.example.com <join code>
scylla-runner run --capacity 2
```

`join` makes the key pair and writes the file (mode 600 on Unix) with the private key; the key never leaves the machine. It checks that it can write the file before it uses the code, and it does not replace a file without `--force`; the old key stays on the App until you revoke it. `run` keeps the stream open, renews its token one minute before its expiry, and connects again after an end (1 to 60 seconds of wait). `join` and `run` wait at most 20 seconds for each answer: the connection, the join, a token and the opening of the stream. `run` exits with the code 78 when the server refuses the runner (a revoked key, a deleted App, an App that runs no job), and each other error exits with the code 1. An HTTP error of a proxy in front of the server is not a refusal of the server: the runner connects again. `--container-runtime` is `auto` by default: at each start the runner looks for `docker`, then `podman`, in the `PATH`. `none` runs no container step, and another value is the name of a program. The settings are also environment values: `SCYLLA_RUNNER_CONFIG`, `SCYLLA_RUNNER_WORKSPACE_ROOT`, `SCYLLA_RUNNER_CAPACITY`, `SCYLLA_RUNNER_CONTAINER_RUNTIME`, `SCYLLA_RUNNER_KEEP_WORKSPACE`. With `SCYLLA_URL` and `SCYLLA_JOIN_CODE`, `run` joins first when the file does not exist, and it does not use them when the file exists. `run --service` is the Windows service; its logs are `runner.<date>.log` next to the file.

The runner tells the feature `checkout` in its hello only when `git --version` runs on the machine. Then it can fetch the code of a job from a linked repository into the work folder before the first node. The files of Git LFS also need `git-lfs`. Use git 2.31 or newer: an older git gets the token of the checkout in its arguments, which other users of the machine can see in the process list, and the runner logs a warning.

### A custom runner

To add code before and after the jobs and the nodes, or to run the nodes on another platform, build a runner of your own on the library `scylla-runner-sdk`. The guide is [`scylla-runner-sdk/README.md`](scylla-runner-sdk/README.md). A custom runner joins and runs as the official runner. The web app shows its program and its version, and the labels that it suggests.

## Logs

The server and the commands write their logs to stderr.

| Setting | Default | What it does |
|---|---|---|
| `SCYLLA_LOG_FORMAT` (`--log-format`) | `auto` | `pretty` for a person, `json` for a machine. `auto` is pretty when stderr is a terminal, else JSON. |
| `SCYLLA_LOG_CLIENT_IP` (`--log-client-ip`) | `truncated` | What the line of a call keeps of the client IP address: `full`, `truncated` (the first 24 bits of an IPv4 address, the first 48 bits of an IPv6 address, the other bits are zero) or `off`. The sessions keep the full address. |
| `RUST_LOG` | `info`, and `warn` for `sqlx`, `hyper`, `h2`, `tonic`, `tower`, `tower_http` | Replaces the default filter. |
| `NO_COLOR` | not set | Removes the colors of the pretty format. A pretty line has colors only in a terminal. |

Each call has one line: its result, its route, its duration, its actor and its IP address. A refusal or an error adds a second line with the cause. A business event has its own line with a tag. A CORS preflight has no line.

```text
19:04:22.113  AUTH      account.created                       user=..3c9e41ec  email=l***@example.com
19:04:22.114  MAIL      verify-email -> l***@example.com      sent
19:04:22.114  OK        AccountService.SignUp                 302ms  anonymous         127.0.0.0
19:04:22.741  UNAUTH    AccountService.SignIn                 285ms  anonymous         127.0.0.0
                        invalid identifier or password
19:04:24.217  DENIED    WorkspaceService.GetWorkspace          22ms  user ..7d02fba7   127.0.0.0
                        permission=get_workspace  object=workspace:..b51e2ae9
```

A JSON line has `ts`, `level`, `event` (`rpc` or the name of a business event), `rpc`, `code`, `ms`, `actor`, `ip`, `request_id`, and the fields of the event. Each answer gives its request id in the header `x-request-id`. `DECISIONS.md` (59) lists the business events. A log line never has a password, a token, a cookie, the value of a secret, the body or the link of a mail, or a full email.

## Deploy

The image `ghcr.io/scylla-ops/scylla-ce:<version>` has the server and the web app, for `linux/amd64` and `linux/arm64`. It listens on the port 8080 and writes JSON logs. The Scylla pipeline `.scylla/pipelines/server-image.yaml` pushes it at each tag (`scripts/server-image.sh`), also with the tag `<major>.<minor>` (the last patch of this minor version) and `latest`. `deploy/compose.yaml` runs it with Postgres, SpiceDB, the migrate job and a daily backup of the two databases:

```sh
cd deploy
cp .env.example .env && chmod 600 .env     # then fill each value: the file tells how to make the keys
docker compose up -d                        # the server on http://127.0.0.1:8080
echo "$PASSWORD" | docker compose run --rm -T scylla-ce user create --email alice@example.com --name Alice --password-stdin --admin
```

To build the image from the sources: `git submodule update --init --recursive`, then `docker build -f docker/server.Dockerfile --build-arg SCYLLA_BUILD=$(git rev-parse HEAD) -t scylla-ce .`.

Each deploy does these steps. `deploy/compose.yaml` does the steps 2, 4 (`migrate`) and 5.

1. Store `SCYLLA_TOKEN_PRIVATE_KEY`, `SCYLLA_SPICEDB_KEY` and `SCYLLA_SECRET_KEY` in a secret store. Make the keys with `token keygen` and `secret keygen`. A key of the `.env` file at the root of the repository (the dev keys) stops the start. With no `SCYLLA_SECRET_KEY`, the server starts but refuses the secrets of the projects (`SECRET_KEY_MISSING`).
2. Run SpiceDB with a Postgres datastore, and set `SCYLLA_SPICEDB_ENDPOINT`.
3. Set `SCYLLA_API_URL` and `SCYLLA_APP_URL` to the public URL of the server, `SCYLLA_SMTP_URL` and `SCYLLA_MAIL_FROM`, and choose `SCYLLA_SIGN_UP_MODE`. An instance admin can replace the SMTP relay at runtime in the web app (Admin > Mail), with no restart: the relay of the mail settings wins, and "Use the server default" gives `SCYLLA_SMTP_URL` back. Its password needs `SCYLLA_SECRET_KEY`.
4. Run `scylla-ce migrate` one time, as a job. Add the first instance admin with `user create --admin`, and the identity providers with `provider add-oidc` or `provider add-github`.
5. Start one server with `scylla-ce serve`: the open streams of the runners are in its memory. A server stops at start if a migration is missing. `SCYLLA_LOG_RETENTION_DAYS` (30) sets the life of the logs of the jobs, and `SCYLLA_NOTIFICATION_RETENTION_DAYS` (90) sets the life of the notifications. Each hour, the server deletes the sessions that ended or that a person closed more than `SCYLLA_SESSION_HISTORY_DAYS` (90) days ago, the links of the mails that were used or that ended more than `SCYLLA_ONE_TIME_TOKEN_RETENTION_DAYS` (30) days ago, the invitations that were accepted or that ended more than `SCYLLA_INVITATION_RETENTION_DAYS` (90) days ago, and the proof of the acceptances of the terms of the accounts deleted more than `SCYLLA_TERMS_PROOF_RETENTION_DAYS` (1827, 5 years) days ago. It also erases the origin of the sign-up of each account 14 calendar months after its creation. With `SCYLLA_WEB_DIR`, the server also serves the built web app on its address (one domain: set `SCYLLA_APP_URL` to the URL of the server); a path that is not a file gives `index.html`.
6. For TLS, set `SCYLLA_TLS_CERT` and `SCYLLA_TLS_KEY`. The web app on the address of the server needs no CORS. For a web app on another origin, set `SCYLLA_CORS_ORIGINS`: a cookie refresh needs one of these origins. With an HTTPS `SCYLLA_API_URL`, the cookies of the server are `Secure` and their names have the prefix `__Host-`: `__Host-scylla_session`, `__Host-scylla_flow` and `__Host-scylla_pending`. With HTTP, they have no prefix: `scylla_session`. Behind one proxy that adds the client address to `X-Forwarded-For`, set `SCYLLA_TRUST_FORWARDED_HEADERS=true`: a session then keeps the last address of this header, not the address of the proxy.
7. Probe `grpc.health.v1.Health/Check`. Stop with SIGTERM: the server ends the running requests. With no terminal, the logs are JSON lines on stderr.
8. The Git providers: `SCYLLA_GITHUB_API_URL` (`https://api.github.com`), `SCYLLA_GITHUB_WEB_URL` (`https://github.com`) and `SCYLLA_GITLAB_URL` (`https://gitlab.com`, the API is at `/api/v4`). The GitHub App of the server needs all of `SCYLLA_GITHUB_APP_ID`, `SCYLLA_GITHUB_APP_SLUG`, `SCYLLA_GITHUB_APP_CLIENT_ID`, `SCYLLA_GITHUB_APP_CLIENT_SECRET`, `SCYLLA_GITHUB_APP_PRIVATE_KEY` (the PEM key, a `\n` is a new line) or `SCYLLA_GITHUB_APP_PRIVATE_KEY_FILE`, and `SCYLLA_GITHUB_APP_WEBHOOK_SECRET`, or none of them. A part of them, or a key that is not an RSA key, stops the start. Keep the secrets in a secret store.
9. To rotate the signing key: set a new key and a new `SCYLLA_TOKEN_KEY_ID`, and keep the old public key in `SCYLLA_TOKEN_PUBLIC_KEYS` for one token lifetime. Never keep the public key of the dev signing key: the server does not start with it.

### Sign-ups by origin

A link of the public site to the app can have `?from=<name>` (1 to 64 lower case letters, digits or dashes). The new account keeps this name as its origin. `deploy/queries/sign-up-sources.sql` counts, for a period in UTC, the accounts created and the accounts with a verified email, for each origin. It only reads. `period_start` is in the period, and `period_end` is not:

```sh
psql "$DATABASE_URL" -v period_start=2027-01-01 -v period_end=2027-02-01 -f deploy/queries/sign-up-sources.sql
```

The comment of the file tells the limits of the numbers.

## Import the old product

One time, into a base with migrations and no user:

```sh
SCYLLA_IMPORT_FROM=postgres://user:password@old-host/scylla SCYLLA_OLD_SECRET_KEY=<old master_key> scylla-ce import
```

The command prints what it imported and each row that it left, with the reason. Each owner and each role runs the hooks of a new member, so an edition with a member limit can leave a role out. The users sign in with their old passwords; their sessions do not come over. The Apps, the runners, the jobs, the logs and the triggers do not come over: a runner joins again with a new key pair.

## Tests

```sh
just test                      # Postgres, the two SpiceDBs and Mailpit must run: just db-up
```

The tests use `spicedb serve-testing` on port 55052: each test gets an empty SpiceDB store.

| Tests | Where |
|---|---|
| Workspaces, projects and their permissions, tokens, Apps and runners, gRPC-Web, CORS, TLS, health, reflection | `scylla-ce/tests/api/` |
| Pipelines: the nodes and their graph, the path of a bad value, the version of a change, each role, the snapshot of a run, the secrets of a run, the delete | `scylla-ce/tests/api/projects/pipelines.rs` |
| Conditional nodes: a switch, a merge and an `error` need, each check at the save with its path, the round trip through the reads, the places of a switch and a merge, the refusal of the export | `scylla-ce/tests/api/projects/conditions.rs` |
| Dashboard layouts: the widgets, the bad values, the version of a change, the list and its pages, the team default, each role, the creator, a private layout | `scylla-ce/tests/api/tenancy/dashboards.rs`, `dashboard_access.rs`, `dashboard_defaults.rs` |
| The activity feed: the row of each change, a failed fire, a missed time, the members, the pages and the count since a time, the bad values, the readers of each area; the rows of the runners, of the GitLab connections and of the changes of an installation; the delete after 30 days | `scylla-ce/tests/api/activity/`, `identity/runners.rs`, `integrations/connections/gitlab.rs`, `integrations/events/installations.rs`, `scylla-core/src/features/activity/tests.rs`, `scylla-core/src/features/projects/triggers/tests.rs` |
| Jobs: the cancel, the rerun, the delete, the lists newest first, who can call them | `scylla-ce/tests/api/projects/jobs.rs` |
| Runner: the join, the order of the nodes, a script with a secret masked in the logs, a retry, the skip after a failure, a cancel that stops the process and its children and deletes the work folder, on Unix and Windows, the name of the machine on the key, the join at a first start | `scylla-runner/tests/runner.rs` |
| Conditional nodes on the runner: a switch on a variable and on an output, `all_matches`, a merge on each branch, an `error` need with `SCYLLA_ERROR`, a failure with no `error` need, a switch on a text that is not a number | `scylla-runner/tests/conditions.rs` |
| Command line of the runner: a used code, a file that cannot be written, a file that exists and `--force`, a closed port, a start with the URL alone, a revoked key and its exit code, the search for the container runtime, the folder and the variables of an old install | `scylla-runner/tests/cli/` |
| The machine of the runner: its start and its memory in the hello, a sample at once after the welcome | `scylla-runner/tests/machine.rs` |
| A container step of the runner: the settings of the runtime stay out of the job, and a container empties a work folder that the runner cannot delete | `scylla-runner/tests/containers.rs` |
| The checkout of the runner against a local bare repository: the commit at depth 1 with a new and an old git, the ref of a pull request, a ref that is not at the commit, no header in `.git/config`, the header masked in the logs, a failed checkout that starts no node, the feature `checkout` in the hello. The version of git, and no header in the arguments of git 2.31 or newer | `scylla-runner-sdk/src/jobs/checkout/tests.rs`, `scylla-runner-sdk/src/jobs/checkout/git.rs` |
| The calls of the runner against a fake server: the HTTP error of a proxy, a refusal of the server, the limit of 20 seconds of the connection, of the join, of the exchange, of the renewal and of the opening, and an open stream with no limit | `scylla-runner-sdk/src/identity/channel.rs`, `join.rs`, `scylla-runner-sdk/src/stream/session/tests.rs` |
| The real path of a runner on a real machine for each system: install, connected, a job with its log, update, uninstall, both Docker commands | `.github/workflows/runner-install.yml`, `scripts/runner-install-test.sh` |
| Import of the old product: its real schema (`scylla-testkit/src/platform/fixtures/`), the users and their passwords, a disabled user, a user with no email, the workspaces and their owners, the roles, the project ids, the secrets sealed again, the pipelines and a pipeline with a cycle, a second import | `scylla-ce/tests/api/platform/import.rs` |
| Web app: a file, a route of the web app gives `index.html`, the API on the same address, the files in the binary and a folder that comes first, the cache, the security policy and the referrer policy, the compression, an unknown gRPC call | `scylla-ce/tests/api/platform/web.rs` |
| The content security policy of the web app: the hash of an inline script, the API, the hosts of the avatars of github.com, of a GitHub Enterprise and of the GitLab of the settings | `scylla-core/src/api/web/policy.rs` |
| The open items of the dashboard: the jobs and the fires until a later good run, the runners that are not connected, the approvals, the kinds of each role, the new items, the pages, the bad requests | `scylla-ce/tests/api/projects/attention.rs`, `attention_access.rs` |
| Triggers: the schedules, the inputs, a fire now as the runner, the signature of a webhook, a second delivery, a body with no value, a ping, a stopped trigger, the rate limit, the roles, the key of the secrets, the time zone of the workspace, the list of a workspace, the history of the fires and their counts | `scylla-ce/tests/api/projects/triggers.rs`, `trigger_lists.rs`, `trigger_fires.rs` |
| Jobs on the runners: the dispatch with the secrets, the events, the logs and their tail, the role and the capacity, the containers, the cancel, a runner of some projects, the jobs of a disabled runner, the number of jobs of each runner, the stats of the jobs of each runner and who reads them, the figures of the jobs for the dashboard, the busy slots of the runners and their capacity, the conditional jobs and the runners of v0.7.0-rc.1 | `scylla-ce/tests/api/projects/runs.rs`, `scopes.rs`, `disabled.rs`, `held.rs`, `stats.rs`, `job_stats.rs`, `job_stats_scopes.rs`, `slots.rs`, `placement.rs` |
| Apps: the join code and its one use, the exchange of an assertion, each refused assertion, the keys, their names, their last use and their revocation, the delete, the disable and the enable, who can create, read and change them | `scylla-ce/tests/api/identity/apps.rs`, `disable.rs`, `keys.rs` |
| The labels of the runners: the labels of the admins, their checks and who can set them, the automatic labels of the hello, a job with labels only on a runner with each of them, a job with no label on any runner, a new run that keeps its labels, the labels of a pipeline and their checks | `scylla-ce/tests/api/identity/app_labels.rs`, `scylla-ce/tests/api/projects/labels.rs` |
| The icon of an App: a glyph with a color, an image that replaces the old one, the default icon, the checks, who can set it, the icon in the reads and the members, the delete of the image with the App | `scylla-ce/tests/api/identity/app_icons.rs` |
| The icon of a workspace: a glyph with a color, an image that replaces the old one, the default icon, the checks, who can set it, the icon in the reads, the delete of the image with the workspace | `scylla-ce/tests/api/tenancy/workspace_icons.rs` |
| The color of the folder of a group of projects: a color of the theme or a hex color at the creation and at a change, the default color, the checks, who can set it | `scylla-ce/tests/api/projects/group_colors.rs` |
| The install scripts of the runner: the URL, the version, the runner protocols and the downloads of the server in `/install.sh` and `/install.ps1` | `scylla-ce/tests/api/identity/install.rs` |
| API tokens of the Apps: the secret one time and its hint, the exchange, the revocation and the expiry that stop the short tokens at once, a disabled or deleted App, the routes and their checks | `scylla-ce/tests/api/identity/app_tokens.rs` |
| The limits of the API tokens: the read-only, deploy and full presets, a custom list of methods, a list of projects, the check of new limits | `scylla-ce/tests/api/identity/token_limits.rs` |
| App creators: the role `app_creator` creates Apps and manages its own only, and `CheckPermissions` tells `create_app` | `scylla-ce/tests/api/identity/app_creators.rs` |
| Personal tokens: the user as actor, no token from a token, the switch of the instance at once, the switch of a workspace on that workspace only | `scylla-ce/tests/api/identity/personal_tokens.rs` |
| CI identities: a GitHub job of the rule gets a token of its App, another repository, ref, audience or App gets none, a removed rule and a disabled App, the claims of GitLab, the routes and their checks | `scylla-ce/tests/api/identity/ci_identities.rs` |
| HTTP/JSON gateway: a method in proto3 JSON, the errors with their HTTP status and their fields, an unknown or streaming method, the secret of an App or personal token sent directly and its revocation at once | `scylla-ce/tests/api/platform/json.rs` |
| Streams of the runners: the hello and the host, the runner protocols and the compatibility, the presence, only a runner, the renewal of the token, the end at the expiry, a second stream, a revoked key, a deleted App | `scylla-ce/tests/api/identity/runners.rs`, `runner_protocol.rs` |
| Samples of the machines of the runners: the interval in the welcome, a sample, a sample too soon, a CPU use that is not a number, a runner with no sample, the start of the runner, the buckets of `GetAgentMetrics`, who reads them, the bad requests, the delete after 7 days | `scylla-ce/tests/api/identity/agent_samples.rs`, `runner_metrics.rs`, `scylla-core/src/features/identity/runners/tests.rs` |
| Projects: creation, reads, the list and its pages, deletion | `scylla-ce/tests/api/projects/lifecycle.rs` |
| Change of a project: the name and the description, their limits (100 and 101, 1024 and 1025), one line for a name, an empty description, each role | `scylla-ce/tests/api/projects/updates.rs` |
| Secrets: the metadata, no value in an answer, the form of a name and one secret for each name, the size of a value (65536 and 65537 bytes), a new value, a delete, the pages in name order, the delete of a project | `scylla-ce/tests/api/projects/secrets.rs` |
| Access to the secrets: each role on each route, an unknown project or secret, `CheckPermissions`, a server with no key | `scylla-ce/tests/api/projects/secret_access.rs` |
| Permission model: roles in a workspace and on one project, an extension, a new definition | `scylla-ce/tests/api/tenancy/authz.rs` |
| Ownership: a role in a workspace goes down, an App with a role, no SpiceDB for an owner | `scylla-ce/tests/api/tenancy/ownership.rs` |
| The role Workspace owner: its rights, only an owner or an instance admin changes it, the last owner stays, for a user on a workspace only, the Roles page, no move to it, two removals at the same time | `scylla-ce/tests/api/tenancy/owners.rs` |
| Shares: grant and revoke, each role, only the admins give roles, the visible list, an App only in its workspace | `scylla-ce/tests/api/tenancy/grants.rs` |
| Slugs: the form, the reserved names, one workspace for each slug, the slug of a name and its suffix, the slug of a handle, `GetWorkspace` with a slug, `UpdateWorkspace` | `scylla-ce/tests/api/tenancy/slugs.rs` |
| Deletion of a workspace: owners only, an empty workspace only, its invitations and roles go, a project creation, a new owner or an invitation at the same time | `scylla-ce/tests/api/tenancy/deletion.rs` |
| Permissions of a caller: owner, admin, member, viewer, another user, instance admin, a project, the platform, unknown names | `scylla-ce/tests/api/tenancy/checks.rs` |
| Roles: the catalog, the built-in roles, a custom role of the instance or of a workspace, escalation, a used name, a role in use, a change that is live at once | `scylla-ce/tests/api/tenancy/roles.rs`, `role_changes.rs` |
| The limit of the workspaces: the default, the personal workspace, an instance admin, the instance settings, a delete, two creations at the same time | `scylla-ce/tests/api/tenancy/workspace_limit.rs` |
| The lists of workspaces: the owner, the counts and the role of each workspace, the own workspaces of an instance admin, the list of all the workspaces with a search by owner, its pages, the icons, the others only, a caller with no instance role | `scylla-ce/tests/api/tenancy/workspace_lists.rs` |
| Roles of the instance: `Grant` and `Revoke` on the platform, the last admin, what these roles reach, `ListUsers` with the roles, the workspaces and the last sign-in | `scylla-ce/tests/api/tenancy/platform_roles.rs` |
| List of the access: owners and roles of a workspace, roles of a project, the pages, who can read it | `scylla-ce/tests/api/tenancy/access_lists.rs` |
| Accounts: sign-up and its link, the modes, the length of a password (8 and 128), the same answer for each refusal, two sign-ups at the same time, the lock and 50 failures, the reset, the change of a password | `scylla-ce/tests/api/identity/accounts.rs` |
| The personal workspace: it comes with the first proof of the email (the link, a reset, an admin), one time only, its slug, an account of an older version | `scylla-ce/tests/api/identity/personal_workspace.rs` |
| A user that already had its first proof: no second personal workspace, a reset that does not wait for the row of the user | `scylla-ce/tests/api/identity/personal_workspace_once.rs` |
| Handles: the limits and the characters, one user for each handle, the sign-in with a handle | `scylla-ce/tests/api/identity/handles.rs` |
| Profile: the display name, the sign-out of the other sessions, the change of email with the current password and its link, the notice to the old email, the old links stop | `scylla-ce/tests/api/identity/profile.rs` |
| The avatar of a user: the image as a square PNG, its remove, the color of the initials and their checks, the avatars in the members and in the export, the delete of the image with the account | `scylla-ce/tests/api/identity/avatars.rs` |
| Mails: text and HTML bodies, the escape, the token in the fragment of each link, one reset link and one email change link each minute, one email change link each minute to one email | `scylla-ce/tests/api/identity/mails.rs` |
| Deletion of an account: the empty personal workspace, the last owner of a workspace with content, a shared workspace, a workspace that the user left during the deletion, the roles, the last admin, an account that waits for its check | `scylla-ce/tests/api/identity/deletion.rs` |
| Instance admins: only they pass each route of the console, grant and revoke, the last active admin, two admins that disable each other at the same time | `scylla-ce/tests/api/identity/admins.rs` |
| Console of the users: list and filter, create, change, a new email stops the old links, disable, delete, reset link, sessions of a user | `scylla-ce/tests/api/identity/console.rs` |
| Sessions: rotation and reuse, sign-out, list and revoke, a disabled user, the cookie and its origin, the IP address with and without a trusted proxy | `scylla-ce/tests/api/identity/sessions.rs` |
| Identity providers: browser sign-in with OIDC and GitHub, return address, no automatic link, same browser, invitations; `ExchangeIdToken` | `scylla-ce/tests/api/identity/sign_in.rs`, `sign_in_errors.rs`, `sign_in_link.rs`, `sign_in_link_refusals.rs`, `sign_in_mails.rs`, `oidc.rs` |
| The origin of a sign-up: with a password, with a provider and with an invitation, a bad or repeated name, 64 and 65 characters, no change by a second sign-up, a later sign-in or a link; the query of the sign-ups by origin | `scylla-ce/tests/api/identity/sign_up_source.rs`, `provider_sign_up_source.rs`, `scylla-domain/src/identity/sign_up_source.rs` |
| The hook after a sign-up: the new user and the cookies with a password and with a provider, no call for a known email, a later sign-in or a link, a failed hook keeps the account | `scylla-ce/tests/api/identity/sign_up_hook.rs`, `scylla-extension/src/context.rs` |
| The HTTP routes of an edition: the IP address of the client, no address in the log | `scylla-ce/tests/api/platform/edition_routes.rs` |
| Invitations: the role of the link, admins only, the email of the invitation, sign-up with a link | `scylla-ce/tests/api/tenancy/invitations.rs` |
| Open invitations: the list, the revoke, the resend and its cooldown, one open invitation for each email | `scylla-ce/tests/api/tenancy/open_invitations.rs` |
| An acceptance at the same time as a revoke or a resend | `scylla-ce/tests/api/tenancy/invitation_races.rs` |
| Cookie choices: a record with no token, a withdrawal as a new record, the user of a token in the export and the deletion, the token of an App, each field, the limit of an address | `scylla-ce/tests/api/platform/consent.rs` |
| Route rule: no check, a group check, the own check, an error | `scylla-ce/tests/api/platform/routes.rs` |
| Tasks of an edition: a run at the start with the pool, the log of a failed run | `scylla-ce/tests/api/platform/tasks.rs` |
| Retention: a pass deletes the sessions, the links of the mails and the invitations that ended before their time, and keeps the others; the last sign-in of a user stays; the origin of a sign-up goes after 14 months | `scylla-ce/tests/api/platform/retention.rs`, `scylla-core/src/features/platform/retention/service.rs` |
| The client IP address in the line of a call: the network of the address by default, the full address, no address; the sessions keep the full address | `scylla-ce/tests/api/platform/client_ip.rs`, `scylla-core/src/infra/logs/client_ip.rs` |
| Logs: the request id of each answer, one line with its permission and object for a refusal, the reason of a refusal of a rule, no line for a preflight, no secret and no full email in the lines of a sign-up, a sign-in, a reset and the secrets | `scylla-ce/tests/api/platform/logs.rs` |
| Route permission names, records of the gate | `scylla-extension/src/operation.rs` |
| Schema of the parts, typed values | `scylla-domain/src/authz/tests.rs` |
| `authz!`: schema text, checks of the names, errors | `scylla-macros/src/tests.rs` |
| Hook rollback, order and kind filter | `scylla-core/src/features/projects/tests.rs` |
| Each migration has its line in `scylla-core/migrations.lock` and does not change, the lock grows only at its end, and no migration has a CR | `scylla-core/src/infra/db.rs` |
| The value of a secret opens only with the id of its secret, and the database has no value in clear | `scylla-core/src/features/projects/secrets/tests.rs` |
| Config and command line, the guard against the public dev keys | `scylla-core/src/config.rs`, `scylla-core/src/cli/commands.rs`, `scylla-core/src/infra/dev_keys.rs` |
| Git providers: the settings and all or none of the GitHub App, the claims and the expiry of the JWT of the App, the cache and the scope of the installation tokens, the limits in the headers, the link of the next page, no call to another host, the GitHub and GitLab signatures (good, bad, old) | `scylla-core/src/infra/vcs/tests/` |
| Git providers against a fake provider: the start with and without the GitHub App, the installation tokens and the JWT, the code of a user, the pages, the ETag and 304, the errors | `scylla-ce/tests/api/integrations/runtime.rs` |
| The `access.refused` event of a refusal | `scylla-extension/src/tests.rs` |
| The pretty and JSON lines: alignment, second line, colors, fields, masks | `scylla-core/src/infra/logs/tests.rs` |
| Slugs and the tokens of the list of the access | `scylla-domain/src/tenancy/slugs.rs`, `grants.rs` |
| The names and the values of the secrets, a value hidden in `Debug` | `scylla-domain/src/projects/secrets.rs` |
| Random tokens, PKCE, the encryption of the secrets with and without associated data, cookies and their prefix `__Host-` with HTTPS, the client of a session, the layout of the mails | `scylla-core/src/infra/secret.rs`, `scylla-core/src/features/identity/sessions/cookie.rs` and `client.rs`, `scylla-core/src/features/identity/accounts/letter.rs` |

## Releases for the Enterprise edition

The Enterprise repository takes `scylla-core`, `scylla-domain`, `scylla-extension`, `scylla-proto` and `scylla-testkit` from one Git tag (`scylla-macros` comes with `scylla-domain`). A change to these items can stop its build at the next tag: `Edition`, `Plugin`, `Gate`, the role registry `Grants`, `Mailer`, `Operation`, the hook traits and contexts, `scylla_core::Error`, `parse`, `cli`, `Config`, `ServeOptions`, the domain types, `scylla_domain::authz` and `authz!`, the names of the definitions `actor`, `platform`, `workspace` and `project`, `TestApp`, and the tables `actors`, `users`, `workspaces` and `projects`. `scylla_core::Error` has `Conflict` (`ABORTED`), `NewJob` and `Job` have `trigger_id`, `Config` and `ServeOptions` have `web_dir`, `tokio` has the features `process`, `io-util` and `fs`, `tonic` has `tls-webpki-roots`, the workspace has the dependency `nix`, `CreateContext` and `DeleteContext` have `subject`, `object` and `role` (with `with_member` and `with_object`), `AccountContext` has `hooks`, the core runs the hooks of the kinds `member` and `invitation`, the `tower-http` dependency has the feature `fs`, the core has the dependencies `croner` and `hmac`, `Config` has `log_retention`, `ServeOptions` has `log_retention`, `DomainError` is `Clone` and has new variants, and the core adds the definitions `app` and the kinds `pipeline` and `job` for the hooks. `Gate::issue` takes a `Binding` (none, a session, or the key of an App), and `Principal::new` takes the binding and the expiry of the token. The `Gate` trait has `delete_subject`, `subjects`, `roles` and `permissions`, `EditionBuilder::grants` takes `AccessRoutes` and a required search for the workspace, `AccessError::denied` takes the principal and logs the event `access.refused`, `Config` has `log_format`, `scylla_core::infra::logs` gives the log layer and the masks, the testkit has `Logs`, a `Mail` has an HTML body, and the details of a `Rejection` are texts. The table `workspaces` has a required `slug`. The field `TestApp.sealer` is an `Option`, `NewProject` has a `description`, the table `projects` has a column `description`, a `Name` refuses a control character, and `DomainError` has new variants. `Edition::add_services` takes a `Notifier`, `Config` and `ServeOptions` have `notification_retention`, `admins::grant` and `admins::revoke` take the actor that did it, `AcceptInvitationRequest` has a `oneof target`, `TestApp` has `notification_kinds`, the core adds the definition parts of the inbox to `actor`, and the kinds in `scylla_extension` are `NotificationKind`, `Event`, `Audience` and `Notifier`. `Config` and `ServeOptions` have `vcs` (the settings of the Git providers), and `scylla-testkit` depends on `axum`. `Config` and `ServeOptions` have `retention` (the time of the sessions, the links of the mails and the invitations) and `log_client_ip`. `EditionBuilder::task` adds a background task (`Task`, `TaskContext`, `TaskError`, `ScheduledTask`), and `Edition::tasks` gives them.

## Known limits

- On Windows, the runner stops a step at once, with no grace: a job object has no stop signal.
- The server is one instance: the open streams of the runners are in memory.
- No route reads the value of a secret yet: the dispatch of a job will use `secrets::service::reveal`.
