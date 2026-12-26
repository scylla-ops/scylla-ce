# Changelog

All notable changes to `scylla-ce` are in this file: the core and the `scylla-ce` binary.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). `DECISIONS.md` records
the reason for each choice. An entry marked **Breaking** changes what a deploy or an edition must do.

## [Unreleased]

## [0.8.7] - 2026-12-26

The sign-in with a password and the sign-up follow stricter rules: one least time for each refusal,
and one order for the attempts of one account. The web app of this release is `scylla-web` 0.8.7,
and the runner has the same code as 0.8.6. The server has no new migration and no new setting. The
upgrade from 0.8.6 keeps the data, and the runners of 0.8.0 to 0.8.6 and of 0.7.7 keep working. The
server of 0.8.6 runs on the same schema.

### Changed

- A refused sign-in and a sign-up have a least answer time: 100 ms after the check or the hash of
  the password. A sign-in with the right password of an active account has no wait.
- A wrong password counts for the lockout of the account, also when the client closes the request
  after the check of the password.
- The attempts of one account that come at the same time pass the lockout one after the other, and a
  new password of the account closes the session of each of them.

## [0.8.6] - 2026-12-25

The sign-in and the sign-up follow one rule: an account route never tells if an email exists. Each
linked repository of GitHub follows the access of one person. The web app of this release is
`scylla-web` 0.8.6, and the runner has the same code as 0.8.5. The server has one new migration,
which adds two columns, and no new setting. The upgrade from 0.8.5 keeps the data, and the runners
of 0.8.0 to 0.8.5 and of 0.7.7 keep working. The server of 0.8.5 runs on the new schema.

**Upgrade.** The owners and the admins of a workspace can get a notice about a GitHub account. Then a
person who can access its linked repositories on GitHub connects this account again, before the day of
the notice. The links and the jobs continue until this day.

### Added

- The notice `vcs.access_unproved`: the server could not confirm who has access to some linked
  repositories of a GitHub account. It gives the account, and the day when the first link stops if
  nobody connects the account again: 14 days after the first search.

### Changed

- Each linked repository of GitHub follows the access of one person. For a repository with no known
  person, the server looks for the author of the connection, then for the authors of the links, with
  the GitHub account of their sign-in. A person who has access gives the repository, with no action.
- A GitHub repository links to a project only when a person who gives it has access to it on GitHub.
- When the access of the person ends, each read of the repository stops in 5 minutes at most, and the
  link needs attention with `REPOSITORY_NOT_VISIBLE`. A failure of GitHub refuses the read, and does
  not stop the link. A person with access connects the account again, and the link starts again.
- When GitHub does not answer at an event of a repository, the server checks again for some seconds
  before it gives up the event. The next events of this repository wait, and run in their order.
- When the author of a connection connects the account again, a linked repository that they cannot
  access, and that no other author gives, needs attention.
- The personal workspace of a sign-up with a password now comes when the person verifies the email,
  with the link of the mail or with a password reset. Its slug comes from the handle, else from the
  name, as before. An admin that activates the account or sets its email also gives it. The accounts
  that wait for their check keep their link and their workspace. The accounts of an invitation, of a
  provider, of an admin, of the command line and of the import get their workspace at once, as before.
- `SignIn` gives the same answer for each refusal: an account with an email that is not verified no
  longer gives `EMAIL_NOT_VERIFIED`. With the right password, the server sends a new verify link to
  this account, at most one each 60 seconds. `LinkPendingIdentity` does not change.
- For the editions: the hook `AfterSignUp` can run before the user has a workspace.

### Fixed

- Two sign-ups at the same time with one email both succeed, and make one account.
- An administrator who connects a suspended installation of the GitHub App starts the links that need
  attention because the access of another person ended.

## [0.8.5] - 2026-12-25

The answers of `VerifyEmail` and `ResetPassword` give the email address that the link went to. The
web app of this release is `scylla-web` 0.8.5: its sign-in page opens with this address. No
migration and no new setting. The upgrade from 0.8.4 keeps the data, and the runners of 0.8.4,
0.8.3, 0.8.2, 0.8.1, 0.8.0 and 0.7.7 keep working.

### Added

- The answers of `VerifyEmail` and `ResetPassword` give the email address that the link went to, so
  that the web app opens its sign-in page with the address in the field. A link that is unknown,
  used or expired still gives `INVALID_ARGUMENT`, and no address.
- For the editions: the hook `AfterSignUp` follows each account that a person makes, in the
  transaction of the sign-up. It reads the headers and the cookies of the request. An error of a
  hook never stops a sign-up.
- For the editions: `EditionBuilder::http` adds public HTTP routes on the port of the server. Each
  request has the IP address of the client (`ClientIp`), and its log line has none.

## [0.8.4] - 2026-12-25

The repositories of a GitHub connection now follow what a person can access on GitHub. The web app
of this release is `scylla-web` 0.8.4. The server has one new migration, which adds one table and
two columns. The upgrade from 0.8.3 keeps the data, and the runners of 0.8.3, 0.8.2, 0.8.1, 0.8.0
and 0.7.7 keep working.

### Changed

- A GitHub connection now gives the repositories that the person who connects the account can access
  on GitHub. An owner of the account, or an administrator of the organization, gives each repository
  of the installation, with the new ones. When another person connects the same account, the
  connection also gives the repositories that this person can access.
- The server checks on GitHub that the person still has access. When the access ended, the link needs
  attention with `REPOSITORY_NOT_VISIBLE`, and its jobs do not get the code. A person with access
  starts it again: they connect the account again. The choice of a GitHub account shows this account.
- The connections made before this version keep their links and their jobs. Their list of repositories
  shows only the linked repositories until a person connects the account again, one time. The choice
  of a GitHub account now shows these accounts.
- A new migration adds the table `vcs_repository_grants` and two columns to `vcs_connections`.

## [0.8.3] - 2026-12-25

The web app of this release is `scylla-web` 0.8.3. The server has one new migration, which adds two
columns. The upgrade from 0.8.2 keeps the data, and the runners of 0.8.2, 0.8.1, 0.8.0 and 0.7.7
keep working.

### Added

- A new account keeps the origin of its sign-up: the name of the link of the public site that brought
  the person. `SignUp` takes it in `sign_up_source`, and the start of a sign-in with a provider in
  `/auth/<slug>/start?from=<name>`. A name that is not correct is ignored, and the sign-up continues.
  The origin of an account never changes. "Download my data" shows it, and the server erases it 14
  months after the creation of the account.
- `deploy/queries/sign-up-sources.sql` counts the accounts created and verified in a period, for each
  origin.
- A new migration adds the column `sign_up_source` to `users` and to `sign_in_flows`. The server of
  0.8.2 keeps working on the new schema.

### Fixed

- A runner comes back after a failure of the reverse proxy in front of the server, with no manual
  restart. An HTTP error of the proxy, for example a 403, stopped the runner with "the server
  refuses the runner", and a call with no answer blocked it for ever with no log line. The runner
  now tries again after each of the two, waits at most 20 seconds for each answer, and logs the
  step that got no answer. A join that gets the 401 of a proxy no longer says that the join code is
  wrong. A revoked key or a deleted App still stops the runner with the exit code 78. Update your
  runners to get this fix.

## [0.8.2] - 2026-12-23

The web app of this release is `scylla-web` 0.8.2. The server and the runner have the same code as
0.8.1: no new migration, and the runners of 0.8.1, 0.8.0 and 0.7.7 keep working.

### Added

- From the web app: a right click on a row opens a menu of its actions, in the lists of pipelines,
  jobs, triggers, secrets, members, apps, runners and projects. Shift+F10 and the Menu key open it
  too.

### Changed

- From the web app: each list has rows of the same height, and shows one main action and a menu
  with the others. A list that does not fit in the window shows cards.

### Fixed

- From the web app: a save of a scheduled trigger keeps its hour. Each save moved the hour by the
  offset between the time zone of the browser and UTC. A trigger whose hour already moved is not
  repaired: set its hour again.
- From the web app: a selection ends with its list, thus a bulk delete takes only the items on the
  screen.
- From the web app: a list or a page that does not load says so and has a "Try again" button. It
  said that there was nothing.

## [0.8.1] - 2026-12-22

The web app of this release is `scylla-web` 0.8.1. The server and the runner have the same code as
0.8.0: no new migration, and the runners of 0.8.0 and of 0.7.7 keep working.

### Changed

- From the web app: each list has the same search field, and with the keyboard a control that a
  list, a table or a dialog cuts at its edge comes whole into view, with its focus ring.

### Fixed

- From the web app: the Docker commands of "Add a runner" put the volume on the folder where the
  image of the runner keeps its key (`/var/lib/scylla-agent`). With the commands of 0.8.0, the key
  was not in the volume: the container of an update could not connect, and the runner went
  offline. A runner that you started with a command of 0.8.0 needs a new join code when you
  replace its container.
- `deploy/.env.example`: the comment of `SCYLLA_IMAGE` names the tag `0.8`.

## [0.8.0] - 2026-12-22

The agent is now the runner, in the names and in the texts, and the old names still work. The new
library `scylla-runner-sdk` builds a runner of your own in Rust, and a runner tells its program
and the labels that it suggests. A container node can no longer set a variable that the container
runtime reads on the host: a pipeline that sets `PATH` or a proxy for a container must change.
The web app of this release is `scylla-web` 0.8.0. The upgrade from 0.7.7 keeps the data: one new
migration adds three columns to `apps`, and the runners of 0.7.7 keep working.

### Added

- The hello of a runner tells its program, the version of the program and the labels that it
  suggests (`Host.program`, `Host.program_version`, `Host.suggested_labels`). The server checks
  them, stores them at each hello (migration `20261028000046_runner_program`), and `GetApp` and
  `ListApps` return them. A runner of 0.7.7 tells none. The program is a claim for display only. A
  suggested label never places a job: an admin gives it with `SetAppLabels`. `scylla-runner` tells
  the program `scylla-runner`.
- The library `scylla-runner-sdk`: build a runner of your own in Rust, with hooks before and after
  each job and each run node, and an executor that runs the attempts of the nodes. The official
  runner `scylla-runner` is built on it, with no hook and `LocalExecutor`. The job hooks and the
  session write on the log node `.runner`. The guide is `scylla-runner-sdk/README.md`. 0.8.0
  is the first version with the library.
- `scylla-proto` and `scylla-runner-sdk` are ready for crates.io. The package of `scylla-proto`
  builds with no `protoc` and no submodule. At a tag `v*`, the release workflow publishes the two
  crates when the secret `CARGO_REGISTRY_TOKEN` exists (`scripts/publish-crates.sh`).

### Changed

- The agent is now the runner, in the names and in the texts: the crate and binary `scylla-runner`,
  the image `ghcr.io/scylla-ops/scylla-runner`, the archives `scylla-runner-<target>`, the systemd
  unit `scylla-runner.service`, the Windows service `ScyllaRunner` and the task
  `ScyllaRunner-<user>`, the variables `SCYLLA_RUNNER_*` and the server flags `--runner-downloads-url`
  and `--runner-image`. The old names still work, and the new name wins when both are set. The runner
  uses its old folder (`~/.scylla-agent`, `/var/lib/scylla-agent`, `%LOCALAPPDATA%\scylla-agent`)
  when the new one does not exist. `install.sh --update` and `install.ps1 -Update` replace an old
  install and keep its join. The protos, the database, the role key `agent`, the key `agent` of a
  pipeline file and the volume of the image do not change.
- The log lines of the runner process have the targets of the modules of `scylla-runner-sdk`, for
  example `scylla_runner_sdk::stream::session`, and no longer `scylla_runner::...`. Change a
  `RUST_LOG` filter on `scylla_runner` to `scylla_runner_sdk`.
- The server accepts the log lines of the node `.runner` for each job: the lines of the hooks and
  the executor of a runner.
- `deploy/compose.yaml` and `deploy/.env.example` run the image tag `0.8` of the server.

### Fixed

- The GitHub push of an annotated tag starts its run on the commit of the tag. Before, the run took
  the sha of the tag object, and its checkout failed ("HEAD is …, not the commit …").

### Security

- A container node can no longer set a variable that the container runtime program reads on the
  host: `PATH`, `HOME`, `TMPDIR`, `GCONV_PATH`, `GODEBUG`, `SSL_CERT_FILE`, `SSL_CERT_DIR`,
  `REGISTRY_AUTH_FILE`, `REGISTRIES_CONFIG_PATH`, `NOTIFY_SOCKET`, `HTTP_PROXY`, `HTTPS_PROXY`,
  `NO_PROXY`, `ALL_PROXY`, `SYSTEMROOT`, `WINDIR`, `COMSPEC`, `PATHEXT`, `TEMP`, `TMP`,
  `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `PROGRAMDATA`, `PROGRAMFILES`, `PROGRAMFILES(X86)`,
  `PROGRAMW6432` and `ALLUSERSPROFILE`, and each name that starts with `LD_`, `DYLD_`, `DOCKER_`,
  `CONTAINER_`, `CONTAINERS_`, `_CONTAINERS_`, `PODMAN_`, `BUILDAH_`, `XDG_`, `STORAGE_`, `LISTEN_`,
  `DBUS_`, `OTEL_` or `=`. The check has no regard to case. Before, a pipeline, a secret or a hook
  could change the `docker` or `podman` program that ran, or its daemon. The attempt now fails
  before the runtime starts. A pipeline that sets `PATH` or a proxy for a container must change. Put
  a proxy for containers in the settings of the runtime, for example the `proxies` key of the Docker
  client configuration. A process node does not change.

## [0.7.7] - 2026-12-07

The server now has a public Docker image, `ghcr.io/scylla-ops/scylla-ce`, for `linux/amd64` and
`linux/arm64`, and `deploy/compose.yaml` runs it. The code is now under the FSL-1.1-ALv2 license.
The web app of this release is `scylla-web` 0.7.7 (a taller node dropped on the canvas no longer
covers the node below it). The upgrade from 0.7.6 keeps the data: no new migration.

### Added

- The license of the code: the Functional Source License 1.1, ALv2 Future License (`LICENSE`).
  Each version becomes Apache-2.0 two years after its release.
- The image of the server, `ghcr.io/scylla-ops/scylla-ce`, with the web app, for `linux/amd64` and
  `linux/arm64`. The Scylla pipeline `server-image` pushes it at each tag (`<version>`,
  `<major>.<minor>` and `latest`), and the image of 0.7.6 is the first. `deploy/compose.yaml` runs it with Postgres,
  SpiceDB, the migrate job and a daily backup of the two databases.

### Fixed

- `scylla-ce --version` gives `scylla-ce <version>`, not `scylla-core <version>`, and the first
  line of `scylla-ce --help` tells what the binary is.

## [0.7.6] - 2026-12-02

The agent no longer loses its stream every 30 minutes behind a reverse proxy that limits the read
time of a request (for example Traefik in Pangolin): it learns the age of the cut and renews its
stream before it. The web app of this release is `scylla-web` 0.7.6 (a Release notes page in Help
and a shorter What's new dialog). The upgrade from 0.7.5 keeps the data: no new migration.

### Fixed

- The agent learns the age at which a proxy cuts its stream (for example the read timeout of 30
  minutes of Traefik in Pangolin), and then closes each stream itself before this age and opens a
  new one at once. The warning `the stream ended ... h2 protocol error` stops after two cuts, and no
  message of a job is lost at the change of stream.

## [0.7.5] - 2026-12-02

### Added

- The core instance setting `pending_jobs_limit` (30 by default on each instance, 0 for no cap) caps
  the pool jobs (status pending, no agent) of each pipeline. Migrations `20261028000043`,
  `20261028000044` and `20261028000045` add the setting, the column `jobs.cancel_reason` and the
  skipped fires of a schedule. The protos add `Job.cancel_reason` (`QUEUE_FULL`),
  `RecentJob.cancel_reason` and `pending_jobs_limit`.
- The notification and the activity row `pipeline.queue_full` tell, at most once each hour for a
  pipeline, that its queue was full and that the server cancelled its oldest waiting jobs.

### Changed

- A new job past the cap cancels the oldest waiting job of its pipeline with the reason
  `queue_full` in the same transaction, and its VCS report gets its final state. The housekeeping
  task deletes a dropped job 24 hours later, once its VCS report is sent.
- A fire of a cron trigger is recorded as skipped, with no job, while a job of the same trigger
  still waits for an agent. Run now and the webhooks never skip.

## [0.7.4] - 2026-11-30

### Changed

- The header of `install.sh` and the README now say that the Linux agent install adds its service
  user `scylla-agent` to the group `docker`, which gives it root rights. With the runtime `none`, the
  script does not add the user.

### Fixed

- The server SVG of a glyph avatar with a straight-line shape (`variant05`, `variant06`) and a
  gradient now shows its glyph: the stroke uses a copy of the gradient in drawing units, the same
  as the web app.
- The server SVG of a glyph avatar with a rotation or a size below 100% now fills its corners: no
  mask cuts the tint and the shoulders to the frame, and only the clip of the avatar cuts them. An
  avatar with no rotation and a size of 100% or more keeps its look. A saved avatar keeps its old
  SVG until the next save.

## [0.7.3] - 2026-11-27

### Added

- The mail relay of an instance, set at runtime (`MailSettingsService`). An instance admin sets the
  SMTP relay of the server: host, port, security (TLS, STARTTLS, or none for a local relay), user
  name, password and sender. The next send uses it with no restart, also for a mail that waits in
  the outbox, and `ListSignInMethods` gives its sender. The password is write-only and sealed with
  `SCYLLA_SECRET_KEY` (`SECRET_KEY_MISSING` with no key). With no relay of the instance, the server
  keeps its default: `SCYLLA_SMTP_URL` and `SCYLLA_MAIL_FROM`, else a log of the mails.
  `ResetMailSettings` removes the relay. `SendTestMail` sends one test mail at once and returns the
  answer of the relay or its error. Only an instance admin, or a role of the instance with the
  permission `instance_settings.manage`, uses these routes. A relay that the server cannot use at
  its start keeps the mails in the outbox, and settings that it cannot read do not stop its start.
  The log has the new events `mail.settings_changed`, `mail.settings_reset`,
  `mail.settings_unusable` and `mail.tested`, and `mail.sent`, `mail.failed` and `mail.dropped` add
  the host of the relay, never its user name or its password. The new migration only adds the table
  `mail_settings`. For the editions, `Mailer::relay` (with a default body) gives the host of the
  mail server for the log.
- Custom project icons. A project keeps a glyph with a color token or a `#RRGGBB` color, or an
  uploaded image. The new migration adds the table `images` and nullable columns of `projects`. The
  server re-encodes each uploaded image (PNG, JPEG or WebP, 1 MB max) as a square PNG of 256 px, and
  the public route `GET /images/{id}` serves it with `nosniff` and a sandbox CSP. The server refuses
  an SVG. Only a member that can update the project changes its icon. The `image` crate is a new
  dependency.
- `ListProjects` searches the projects of a workspace in their name, description, repository and
  pipeline names, sorts them (position, name, last job, failed first), keeps only the failing or the
  running ones, and returns their counts. `ListRepositoryLinks` returns the repository links of a
  workspace, or of at most 100 projects, in one call, with no link for a project that the caller
  cannot read. No migration.
- A photo for each user and an icon for each App. A user sets an image or the color of the initials
  with `UpdateProfile`. An admin of the workspace sets the icon of an App with `SetAppIcon`: a glyph
  with a color, an image, or the default icon. The images go through the image service of the
  project icons. The server deletes the old image when it gets a new one, when a user deletes the
  account, and when an admin deletes the App. `ListMembers` gives the photo of a user and the icon
  of an App, and the export of an account gives the photo. The new migration only adds nullable
  columns.
- Groups of projects in a workspace. The new migration adds the table `project_groups` and the
  nullable columns `projects.group_id` and `projects.position`. The owners, the admins and the
  members of a workspace create, rename, reorder and delete its groups, and the editors of a project
  also move it to a group. When a group is deleted, its projects go to no group. `ListProjects`
  finds the projects of one group, the projects with no group, or at most 100 given projects, and
  the position order uses the place of each project in its group.
- Workspace icons and group folder colors. A workspace keeps a glyph with a color token or a
  `#RRGGBB` color, or an uploaded image, as a project does: only a member who can update the
  workspace changes it, and the server deletes the old image. A project group keeps a folder color
  (a color token or `#RRGGBB`); a bad color gives INVALID_ARGUMENT.
- Glyph avatars for people and Apps. The server checks the options, draws the SVG with
  `dicebear-core` 11 and the shared style file (the 35 shapes of "Glyphs" and the Scylla head),
  keeps it in the images store (`image/svg+xml`, served from `/images/{id}` with the strict headers)
  and keeps the options in `images.glyph` for a new edit. A project or a workspace refuses a glyph
  avatar. The migration adds the column `images.glyph`.
- The photo of the provider as the avatar. At a sign-up with GitHub or OIDC, the server downloads
  the photo of the provider one time (the GitHub `avatar_url`, the OIDC claim `picture`) and keeps
  it as the profile photo, through the image service of the uploads. A failed download goes to the
  log (`account.avatar_import_failed`), and the account keeps the initials. `ImportAvatar` downloads
  the photo of a linked identity again when the user asks and replaces the current photo, and
  `ListIdentities` gives `has_picture`. The download goes only to a public address over HTTPS, with
  no redirect, no proxy and no credential, in 5 seconds and 1 MB at most, and keeps only a PNG, JPEG
  or WebP image. A GitHub photo comes only from an avatar host of the configured GitHub. The new
  migration only adds the nullable columns `external_identities.picture_url` and
  `pending_links.picture_url`.
- Search for the search bar of the web app. `ListPipelineJobs` and `ListWorkspaceJobs` find the jobs
  by number (the last 8 characters of the id), branch, tag, commit title or pipeline name
  (`JobFilter.query`), and `ListWorkspaceTriggers` finds the triggers by name, pipeline name or
  project name. The new route `ListWorkspaceSecrets` (permission `list_workspace_secrets`) gives one
  page of the secrets of a workspace, with no value and with the name of their project, only in the
  projects where the caller can list the secrets: a caller with no role gets an empty list. A search
  text has 100 characters at most, else INVALID_ARGUMENT. No migration.

### Changed

- The Windows checks of the agent (clippy and the unit tests of `scylla-agent`) run in Scylla, on a
  Windows agent (`.scylla/pipelines/agent-windows.yaml`, check run `scylla/agent-windows`), not in
  GitHub Actions. The pipeline files of the Linux checks ask the label `linux`, so the Windows agent
  does not take their jobs. Only the macOS checks of the agent and the release stay in GitHub
  Actions.
- `ListProjects`: `ProjectCounts.running` and the health `PROJECT_HEALTH_RUNNING` no longer count a
  project whose jobs only wait for an agent or for an approval. Such a project counts in the new
  `pending` and has the new health `PROJECT_HEALTH_PENDING`. The order "failing first" puts the
  projects with a job that runs before the projects with a job that waits. `ListPipelineSummaries`
  gives the new `live_status` of each pipeline, and still fills the deprecated `active`.

### Fixed

- Account mails with fewer spam signals, and a reference for each sent mail. The HTML body has no
  hidden preheader and no filler of invisible characters. The SMTP mailer gives the host of
  `SCYLLA_APP_URL` in `EHLO`, not `[127.0.0.1]` (a name in the path of `SCYLLA_SMTP_URL` wins). The
  log line `mail.sent` has the `Message-ID` of the mail and the answer of the mail server with its
  queue id. For the editions, `Mailer::send_traced` (with a default body) returns this
  `MailReceipt`, and `SmtpMailer::new_for_app` gives the host of the web app in `EHLO`.
- The agent image runs `tini` as PID 1. It reaps the processes that the jobs leave, so an agent that
  runs for a long time no longer fills the process table with zombie processes and then fails to
  start a process. The `docker run` commands do not change.
- A list of role holders (`ListRoleHolders`) gives the avatar of each user and the custom icon of
  each app. Before, a role page showed the default avatar for each holder.
- An instance admin got each workspace of the instance from `ListWorkspaces`. `ListWorkspaces` and
  `GetWorkspace` now give the details of each workspace (the first owner, the number of members and
  projects, the last activity and the role of the caller), `only_with_role` keeps only the
  workspaces of the caller, and the new route `ListAllWorkspaces` (permission `list_all_workspaces`,
  area `workspaces.view`) gives one page of all the workspaces with their icons, with a search on
  the name, the slug and the owner, an order and a total. A normal user gets the same workspaces as
  before.
- A notification gives the icon of its workspace and the avatar or the icon of the actor. A row
  about the reader gives no workspace icon without an open invitation, because an image id opens the
  image. A row of `ListUsers` gives each workspace with its icon, whether the user owns it, and the
  name of the first owner.

## [0.7.2] - 2026-11-25

### Added

- Scylla pipelines next to file pipelines. In a project that takes its pipelines from the repository
  files, the Scylla pipelines stay, and `CreatePipeline` makes new ones. A file of the default
  branch that takes the key of a Scylla pipeline wins: the Scylla pipeline sends no report, and a
  new name with the key of a file gives `PIPELINE_KEY_TAKEN`. The pipeline summaries return both
  kinds with their source. The new migration only adds nullable columns.
- Git events for a Scylla pipeline in such a project. `SetPipelineGitEvents` lets a workspace admin
  allow or revoke its push, pull request and tag triggers (permission `set_pipeline_git_events`, in
  the new area `git_events`). Only the admins of a workspace hold it: no role of a project has it.
- `ResendVerificationEmail`. A person with an email that is not verified asks for a new verify
  link. The server allows 5 new links an hour for one email and 20 for one IP address, and gives
  the same answer for each email. `ListSignInMethods` gives the sender of the mails
  (`SCYLLA_MAIL_FROM`).
- The mail outbox. A change puts its mail in the outbox in its transaction, and one task of the
  server sends it. After a transient error, the server tries again for 24 hours. A sent mail keeps
  no content, and each mail has a `Message-ID` on the domain of the sender. The log shows
  `mail.sent` with the number of attempts. The new migration only adds a table.

### Changed

- **Breaking** for an edition with its own mailer: `MailError` has the fields `reason` and
  `permanent`, made with `MailError::transient` or `MailError::permanent`, and `Mailer::delivers`
  tells if a mailer sends the mails. In the testkit, `Mailbox::to` and `Mailbox::token` are async:
  they first wait for the first send of each mail of the outbox. `fail_next` and `refuse_sends` give
  transient and permanent errors.
- A sign-up with an email that is not verified sends a new verify link to the pending account, at
  most one each 60 seconds, and the account does not change.

### Fixed

- The creation of a pipeline from the create page saves the agent labels with the pipeline, so its
  first job goes only to an agent with each label. A test of the API covers `CreatePipeline` with
  labels.

## [0.7.1] - 2026-11-24

### Added

- Agent labels. An agent gets automatic labels from its host (`linux`, `macos` or `windows`,
  `x64` or `arm64`, and `container` when it has a container runtime), and the admins of a
  workspace give it more with `SetAppLabels` (permission `set_app_labels`). A pipeline file
  asks labels with `agent.labels` (16 at most). A job keeps the labels of its pipeline, a
  rerun keeps them, and an agent claims only the jobs whose labels it has. A job that waits
  for such an agent shows it on its page and in the queued GitHub check run. The new migration
  only adds.

### Changed

- `scylla-core/migrations.lock` holds the checksum of each migration, not only of the released ones:
  a new migration adds its line in the change that adds it, and a test fails when a migration has no
  line or a line changed. `scripts/check-structure.sh` also fails when a migration of the last
  release tag changes or goes. Each upgrade from 0.7.0 keeps the data, with no reset of the
  database.
- The checks of a pull request run in Scylla, on a Scylla agent (`.scylla/pipelines/ci.yaml`), not
  in GitHub Actions. The jobs of the agent for macOS and Windows and the release stay in GitHub
  Actions for now.

## [0.7.0] - 2026-11-24

A new backend: a new server, a new API, a new agent and a new web app. This is not an upgrade in
place: read the **Breaking** entries of Changed before you move from 0.6.

### Added

**Server**

- One port for everything: the web app, gRPC, gRPC-Web, an HTTP/JSON gateway for the unary methods
  (`POST /api/<package>.<Service>/<Method>`), the browser routes and the webhooks. The binary holds
  the build of the web app and serves it with no setting, and `SCYLLA_WEB_DIR` replaces it with a
  folder. Hashed files have a cache of one year, pages have `no-cache`, and files go out compressed.
- The answers of the web app have a `Content-Security-Policy` that allows only the own origin, the
  API and the avatar hosts of GitHub, GitLab and Gravatar, and `Referrer-Policy:
  strict-origin-when-cross-origin`. With HTTPS, the cookies of the server have the prefix `__Host-`.
- TLS in the server, a health service, the gRPC reflection v1 and v1alpha (a client such as
  `grpcurl` lists the services and calls them with no copy of the protos), and a stop that ends the
  running requests. The server refuses a public dev key on an address that other machines can
  reach.
- Readable call logs with request ids and business events, and JSON lines with no terminal. Each
  refusal goes to the log. `SCYLLA_LOG_CLIENT_IP` keeps the full, the truncated or no IP address of
  a client.
- A build that is not a release shows its commit in its version (`0.7.0+240da00`, or `0.7.0+dev`):
  in `--version` of the server and of the agent, in the hello of the agent and in
  `GetCapabilities`. Only the release workflow (`SCYLLA_RELEASE=true`) gives the bare version.
  `GetCapabilities` also gives the agent protocols of the server and the image of the agent.
- **Edition contract:** plugins and an edition builder, with hooks by event and by resource kind
  (`BeforeDelete` too, and `CreateContext::with_object`), the hooks of the memberships, background
  tasks (`EditionBuilder::task`), notification kinds (`EditionBuilder::notification_kind`,
  `ServiceContext::notifier`), the export and the deletion of the data of a user (`ExportUser`,
  `AfterDeleteUser`), and the methods of an edition on the JSON gateway.

**Access and accounts**

- Zero-trust access: Biscuit tokens and SpiceDB permissions, with one permission for each route and
  a typed permission model (`authz!`). An unknown resource gives `PERMISSION_DENIED`, the same
  answer as a refusal. `CheckPermissions`, `ListHeldPermissions` and the list of the access to an
  object.
- Custom roles, built-in roles and roles of the instance, with a catalog of the permissions. A
  permission brings each permission that its pages need, also in another area. The owners of a
  workspace hold the built-in role Workspace owner: only an owner or an instance admin gives it
  (`manage_owners`), and the last owner stays. A person needs a role in the workspace to get a role
  on a project, and an invitation keeps this rule. The members of a workspace and of a project, the
  effective access of a member and the holders of a role show no instance admin.
- Accounts: a password sign-in, cookie sessions, the check of an email, the reset of a password,
  handles and the deletion of an account. A sign-in with an identity provider (OIDC or GitHub)
  never links an account by its email: a person links an identity with the password of the
  account, and gets a mail at each link and each unlink. A failed sign-in in a browser goes to a
  page of the web app, with a code.
- The mails of the accounts have the look of the web app: the logo, a badge, the facts of the
  event, one button and a dark theme. Mails tell a changed password, a session closed after a
  second use of its refresh token, a locked account and a new personal token.
- Instance admins and a console of the users. Personal tokens, with a switch on the instance and on
  each workspace. `UserStateService` keeps the state of the web app of each user, at most 32 keys
  and 64 KiB.

**Workspaces, notifications and activity**

- Workspaces with a slug, an IANA time zone (`UTC` for a new workspace) and invitations, and a
  limit of the workspaces of each user. The change of a project, and the encrypted secrets of a
  project.
- An inbox for each person (`NotificationService`): an invitation, a change of a role, of an owner
  or of an instance admin, and a change of the account. A row holds a kind and its parameters, so a
  client shows it in the language of the reader. Rows go after
  `SCYLLA_NOTIFICATION_RETENTION_DAYS` (90), and one person keeps at most 1,000.
  `AcceptInvitation` and `DeclineInvitation` answer an invitation from its row.
- The activity feed of a workspace (`ListActivity`): the end of each job, and each change of the
  triggers, the secrets, the members, the Git connections and the agents. A row shows only to the
  readers of its area, and goes after 30 days.

**Pipelines and jobs**

- Pipelines of 1 to 256 nodes, jobs and their run on the agents, with the logs and their live tail.
  The places of the nodes on the canvas (`SavePipelineLayout`) do not change the version of a
  pipeline.
- Conditional nodes. A switch checks its cases (texts, numbers, variables and the outputs of earlier
  nodes) and opens one port or more, with no process. A merge joins branches. The port `error` of a
  run node takes its failure, and the job still fails. A step writes `KEY=value` lines to
  `$SCYLLA_OUTPUT`, and a node after a failure gets `SCYLLA_ERROR`. A node on a path that the job
  did not take is skipped. `ExportPipeline` refuses a pipeline with conditional nodes
  (`CONDITIONAL_NODES`), because a pipeline file has no switch, no merge and no need with a port.
- The library of a workspace (`FragmentService`): fragments are groups of nodes that the pipelines
  of the workspace share. A fragment has versions that never change, and the favorites of each
  reader. A pipeline keeps the nodes of a fragment and a link to its version
  (`Pipeline.fragment_links`): a new version is only proposed. A delete keeps the pipelines that
  link the fragment. A fragment can come from a package of an outside registry (`FragmentOrigin`):
  a linked fragment takes the versions of the package with `AcceptOriginVersion`, and a fork
  changes its own. New catalog cells `library.view`, `library.create` and `library.manage`.
- Cron and webhook triggers. A cron schedule uses the time zone of the workspace, and a change of
  the zone moves the next fires. A webhook can have conditions on a header or on a value of the
  body (is, matches or is one of): a delivery that does not match starts no job and shows as
  skipped. The history keeps each fire and each missed cron time for 30 days
  (`ListWorkspaceTriggers`, `ListTriggerFires`, `GetTriggerFireStats`).
- The data of the dashboard: `ListPipelineSummaries` (the recent jobs, the health and the triggers
  of the pipelines), `GetJobStats` (the counts, the durations and the waits of the jobs of a period,
  in buckets of the time zone of the workspace), `ListAttentionItems` (the open items that need a
  person) and `DashboardService` (the saved layouts and the team default). Each job keeps its
  origin, and the job lists filter on the states, the origins, the time, the projects and the
  pipelines.

**Apps and agents**

- Apps with join codes and named keys, API tokens with limits, CI identities, and the role App
  creator. An app can be disabled and enabled, and a key records its last use.
- The `scylla-agent` binary, on Linux, macOS and Windows, installs in one command
  (`GET /install.sh`, `GET /install.ps1`). The script downloads the agent of the release of the
  server, checks its SHA-256, and joins with a temporary file before any change on the machine. It
  takes `--url`, `--capacity`, `--container-runtime`, `--no-service`, `--binary`, `--update`,
  `--uninstall` and `--force`. The agent is a systemd service on Linux, a LaunchAgent of the user on
  macOS, and the service `ScyllaAgent` on Windows, or a task of the user with no admin rights.
  `SCYLLA_AGENT_DOWNLOADS_URL` and `SCYLLA_AGENT_IMAGE` replace the downloads and the image for a
  mirror.
- The image `ghcr.io/scylla-ops/scylla-agent`, with the user id 10001 and the Docker CLI. At each
  tag, the release workflow builds the archives of six platforms, `SHA256SUMS` with a build
  attestation, and a signed image.
- The agent runs process steps and container steps (`--container-runtime auto` looks for `docker`,
  then `podman`). It writes a failed attempt in the logs of the node, prints each error with its
  cause, and exits with the code 78 on a refusal for good. It sends the CPU use and the used memory
  of its machine each minute, and the server keeps the samples for 7 days (`GetAgentMetrics`,
  `GetSlotUsage`).
- An agent tells its agent protocol and its build commit in its hello. The server compares the
  protocol, not the version text, gives each agent a compatibility and its missing features, and
  refuses an agent under its minimum protocol (`AGENT_TOO_OLD`). An agent can run the jobs of some
  projects only, and the server gives the job stats of each agent for a period.

**GitHub and GitLab**

- A workspace connects to GitHub (the Scylla GitHub App) and to GitLab (the token of a service
  account). An instance admin makes the GitHub App of a self-hosted server with the GitHub manifest
  flow (`VcsAppService`). No answer and no log line has a token.
- A project links a repository, and takes its pipelines from the editor or from the pipeline files
  of the repository (`.scylla/pipelines/`, in TOML, YAML or JSON). A file pipeline is read only, and
  gets the triggers of the `on` table of its file. `ValidatePipelineFile` gives each error with its
  line and column, `ExportPipeline` writes a pipeline as a file, and `GET /schemas/pipeline-v1.json`
  gives the JSON Schema of the files.
- Push, pull request and tag triggers, with the globs of the branches and of the tags, the events
  and the drafts of a pull request, and `[skip ci]`. The server takes the webhooks of GitHub and
  GitLab and checks their signature before any write, and a link polls when the webhooks do not
  arrive. A pipeline has one run for each commit.
- A job on a commit gets its code on the agent before its first node, with a token that can only
  read the repository, and each node gets the `SCYLLA_GIT_*` variables. A run from a fork waits for
  an approval and gets no secret value (`ApproveJob`, `RejectJob`).
- Each run reports its state to the provider, through an outbox with retries: a check run on GitHub
  and a commit status on GitLab. `SetMergeBlock` blocks the merge of a pull request until a pipeline
  passes. A refused call or an expiring GitLab token moves the connection to "Needs attention", and
  the owners and the admins of the workspace get a notification.

**Legal and privacy**

- The legal settings of the instance (`LegalService`): the operator, the privacy contact and seven
  legal documents, each a link or a text in Markdown, with what changes in each version. The footer
  of each mail links to them.
- The acceptance of the terms of service. A sign-up with a password accepts their current version,
  and `AcceptTerms` keeps the acceptance of each new version, with its method as proof. The proof of
  a deleted account stays for `SCYLLA_TERMS_PROOF_RETENTION_DAYS` (1827, 5 years) days, with a hash
  of its email.
- `ExportAccountData` gives the data of an account as one JSON document, with no secret.
  `ConsentService.RecordConsent` keeps each choice about cookies.

**Import**

- `scylla-ce import` imports a 0.6 database one time, into a new database with no user. It copies
  the users and their passwords, the instance admins, the organizations as workspaces with their
  owners, the roles, the projects, the secrets (sealed again with `SCYLLA_OLD_SECRET_KEY`) and the
  pipelines. It prints what it imported and each row that it left, with the reason.

### Changed

- **Breaking:** a new backend replaces the 0.6 server. This is not an upgrade in place: install 0.7
  with a new database, then run `scylla-ce import` one time. The users sign in with their old
  passwords, and their sessions do not come over. The apps, the agents, the jobs, the logs and the
  triggers do not come over: each agent joins again with a new join code.
- **Breaking:** the server needs SpiceDB with a Postgres datastore, and new settings:
  `SCYLLA_SPICEDB_ENDPOINT`, `SCYLLA_SPICEDB_KEY`, `SCYLLA_TOKEN_PRIVATE_KEY` (`token keygen`),
  `SCYLLA_SECRET_KEY` (`secret keygen`), `SCYLLA_API_URL`, `SCYLLA_APP_URL`, `SCYLLA_SMTP_URL`,
  `SCYLLA_MAIL_FROM` and `SCYLLA_SIGN_UP_MODE` (`invite_only` by default). Make new keys: a server
  that other machines can reach does not start with a public dev key of the repository.
- **Breaking:** run `scylla-ce migrate` as a job before `scylla-ce serve`. It applies the migrations
  and writes the SpiceDB schema, and a server stops at its start when a migration is missing.
- **Breaking:** the code is in two repositories, in one direction. `scylla-ce` holds the core and is
  public, and `scylla-ee` adds to it with plugins. The protos come from the submodule `proto`
  (`scylla-protos`), and the web app from the submodule `web` (`scylla-web`): clone with
  `--recursive`.
- The schema only grows from 0.7.0: a schema change is a new migration, and a released migration
  never changes, so an upgrade keeps the data. `scylla-core/migrations.lock` holds the checksum of
  each released migration, and a test fails when a released migration changes or goes, or when a
  migration has a CR. The SpiceDB schema also only grows.

[Unreleased]: https://github.com/scylla-ops/scylla-ce/compare/v0.8.7...HEAD
[0.8.7]: https://github.com/scylla-ops/scylla-ce/compare/v0.8.6...v0.8.7
[0.8.6]: https://github.com/scylla-ops/scylla-ce/compare/v0.8.5...v0.8.6
[0.8.5]: https://github.com/scylla-ops/scylla-ce/compare/v0.8.4...v0.8.5
[0.8.4]: https://github.com/scylla-ops/scylla-ce/compare/v0.8.3...v0.8.4
[0.8.3]: https://github.com/scylla-ops/scylla-ce/compare/v0.8.2...v0.8.3
[0.8.2]: https://github.com/scylla-ops/scylla-ce/compare/v0.8.1...v0.8.2
[0.8.1]: https://github.com/scylla-ops/scylla-ce/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/scylla-ops/scylla-ce/compare/v0.7.7...v0.8.0
[0.7.7]: https://github.com/scylla-ops/scylla-ce/compare/v0.7.6...v0.7.7
[0.7.6]: https://github.com/scylla-ops/scylla-ce/compare/v0.7.5...v0.7.6
[0.7.5]: https://github.com/scylla-ops/scylla-ce/compare/v0.7.4...v0.7.5
[0.7.4]: https://github.com/scylla-ops/scylla-ce/compare/v0.7.3...v0.7.4
[0.7.3]: https://github.com/scylla-ops/scylla-ce/compare/v0.7.2...v0.7.3
[0.7.2]: https://github.com/scylla-ops/scylla-ce/compare/v0.7.1...v0.7.2
[0.7.1]: https://github.com/scylla-ops/scylla-ce/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/scylla-ops/scylla-ce/compare/v0.6.0...v0.7.0
