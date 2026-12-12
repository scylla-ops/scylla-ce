#!/usr/bin/env bash
# The real path of a runner against a running server: install, connected, a job with its log,
# update, uninstall. It needs curl and jq.
#
#   SERVER=<url> SCYLLA_CE=<server binary> RUNNER_BIN=<runner binary> \
#     scripts/runner-install-test.sh <linux|linux-old|macos|macos-old|windows|windows-old|windows-user|no-service|no-service-old|docker>
#
# PSQL is the psql program, and DATABASE_URL is the database of the server. The modes that end with
# -old install the agent of v0.7.7 first, from its release or from OLD_RUNNER_BIN.
set -euo pipefail

mode=$1
token=""
workspace=""

step() {
  echo "::: $*"
}

die() {
  echo "FAILED: $*" >&2
  exit 1
}

api() {
  curl -sS --fail-with-body -H "authorization: Bearer $token" -H 'content-type: application/json' \
    -d "$2" "$SERVER/api/$1"
}

until_true() {
  local what=$1 tries=$2
  shift 2
  for _ in $(seq "$tries"); do
    if "$@"; then
      return 0
    fi
    sleep 2
  done
  die "$what"
}

setup() {
  local user
  user=$("$SCYLLA_CE" user create --email "runner-$RANDOM$RANDOM@example.com" --name runner 2>/dev/null | tail -n 1 | tr -d '\r')
  token=$("$SCYLLA_CE" token create --actor "$user" --ttl 3600 2>/dev/null | tail -n 1 | tr -d '\r')
  workspace=$(api scylla.workspaces.v1.WorkspaceService/ListWorkspaces '{}' | jq -r '.workspaces[0].id.value')
  [ -n "$workspace" ] && [ "$workspace" != null ] || die "no workspace"
}

new_app() {
  local created
  created=$(api scylla.apps.v1.AppService/CreateApp \
    "$(jq -n --arg w "$workspace" --arg n "$1" '{workspaceId: {value: $w}, name: $n, runner: true}')")
  app=$(jq -r '.app.id.value' <<<"$created")
  code=$(jq -r '.joinCode' <<<"$created")
  [ "$code" != null ] || die "no join code"
  api scylla.access.v1.AccessService/Grant \
    "$(jq -n --arg w "$workspace" --arg a "$app" \
      '{object: {kind: "workspace", id: {value: $w}}, role: "runner", actorId: {value: $a}}')" >/dev/null
}

connected() {
  [ "$(api scylla.apps.v1.AppService/GetApp "$(jq -n --arg a "$app" '{appId: {value: $a}}')" | jq -r '.app.connected')" = "${1:-true}" ]
}

not_connected() {
  connected false || connected null
}

# Runs one node and waits for its end. `$1` is the JSON of the node, and `$2` is a text of its log.
run_job() {
  local project pipeline job status
  project=$(api scylla.projects.v1.ProjectService/CreateProject \
    "$(jq -n --arg w "$workspace" --arg n "p$RANDOM$RANDOM" '{workspaceId: {value: $w}, name: $n}')" | jq -r '.project.id.value')
  pipeline=$(api scylla.pipelines.v1.PipelineService/CreatePipeline \
    "$(jq -n --arg p "$project" --argjson node "$1" '{projectId: {value: $p}, name: "install", nodes: [$node]}')" | jq -r '.pipeline.id.value')
  job=$(api scylla.pipelines.v1.PipelineService/RunPipeline \
    "$(jq -n --arg p "$pipeline" '{pipelineId: {value: $p}}')" | jq -r '.job.id.value')
  for _ in $(seq 90); do
    status=$(api scylla.pipelines.v1.JobService/GetJob "$(jq -n --arg j "$job" '{jobId: {value: $j}}')" | jq -r '.job.status')
    case "$status" in
      *COMPLETED*) break ;;
      *FAILED* | *CANCELLED*) die "the job ended with $status" ;;
    esac
    sleep 2
  done
  case "$status" in *COMPLETED*) ;; *) die "the job stays in $status" ;; esac
  "${PSQL:-psql}" "$DATABASE_URL" -tAc "SELECT lines::text FROM job_logs WHERE job_id = '$job'" | grep -q "$2" ||
    die "no text $2 in the log of the job"
}

sh_node() {
  jq -n --arg source "$1" '{id: "hello", script: {source: $source}, timeoutSeconds: 120}'
}

install_sh() {
  curl -fsS "$SERVER/install.sh" | sh -s -- "$@"
}

install_ps1() {
  powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "& ([scriptblock]::Create((irm '$SERVER/install.ps1'))) $*"
}

# Writes the install script `$1` of v0.7.7, with the values of this server.
old_script() {
  local root script
  root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
  script=scylla-core/src/features/identity/agents/$1
  git -C "$root" cat-file -e "v0.7.7:$script" 2>/dev/null || git -C "$root" fetch -q --depth 1 origin tag v0.7.7
  git -C "$root" show "v0.7.7:$script" |
    sed -e "s|@SCYLLA_URL@|$SERVER|" -e "s|@SCYLLA_VERSION@|0.7.7|" -e "s|@MIN_PROTOCOL@|0|" -e "s|@CURRENT_PROTOCOL@|0|" \
      -e "s|@DOWNLOADS_URL@|https://github.com/scylla-ops/scylla-ce/releases/download/v0.7.7|"
}

old_install_sh() {
  old_script install.sh | sh -s -- "$@" ${OLD_RUNNER_BIN:+--binary "$OLD_RUNNER_BIN"}
}

old_install_ps1() {
  local file
  file=$(mktemp --suffix .ps1)
  old_script install.ps1 >"$file"
  powershell.exe -NoProfile -ExecutionPolicy Bypass -Command \
    "& ([scriptblock]::Create((Get-Content -Raw '$(cygpath -w "$file")'))) $* ${OLD_RUNNER_BIN:+-Binary '$(cygpath -w "$OLD_RUNNER_BIN")'}"
  rm -f "$file"
}

app_keys() {
  api scylla.apps.v1.AppService/GetApp "$(jq -n --arg a "$app" '{appId: {value: $a}}')" | jq -r '[.keys[].id.value] | join(",")'
}

serve_scripts() {
  curl -fsS "$SERVER/install.sh" | grep -q "SCYLLA_URL='" || die "the server gives no script"
}

expect_failure() {
  local what=$1
  shift
  if "$@" >/dev/null 2>&1; then
    die "$what"
  fi
}

test_linux() {
  local unit=/etc/systemd/system/scylla-runner.service
  new_app linux

  step "a bad code changes nothing"
  expect_failure "a bad code passed" install_sh wrong-code --url "$SERVER" --binary "$RUNNER_BIN"
  [ ! -e "$unit" ] && [ ! -e /usr/local/bin/scylla-runner ] && ! id scylla-runner >/dev/null 2>&1 ||
    die "a bad code changed the machine"

  step "install"
  install_sh "$code" --url "$SERVER" --binary "$RUNNER_BIN"
  until_true "the runner did not connect" 30 connected
  systemctl is-active --quiet scylla-runner || die "the service does not run"
  [ "$(sudo stat -c '%U %a' /var/lib/scylla-runner/runner.json)" = "scylla-runner 600" ] || die "the mode of the file"

  step "a job, on the host"
  run_job "$(sh_node 'echo hello-from-the-runner; id -un')" hello-from-the-runner

  step "a second install stops before any change"
  expect_failure "a second install passed" install_sh "$code" --url "$SERVER" --binary "$RUNNER_BIN"
  systemctl is-active --quiet scylla-runner || die "a second install stopped the service"

  step "update"
  install_sh --update --binary "$RUNNER_BIN"
  until_true "the runner did not come back" 30 connected
  run_job "$(sh_node 'echo after-the-update')" after-the-update

  step "a refused key stops the service"
  local key
  key=$(api scylla.apps.v1.AppService/GetApp "$(jq -n --arg a "$app" '{appId: {value: $a}}')" | jq -r '.keys[0].id.value')
  api scylla.apps.v1.AppService/RevokeAppKey "$(jq -n --arg a "$app" --arg k "$key" '{appId: {value: $a}, keyId: {value: $k}}')" >/dev/null
  sudo systemctl restart scylla-runner || true
  sleep 10
  [ "$(systemctl show -p Result --value scylla-runner)" = exit-code ] || die "the result of the service"
  [ "$(systemctl show -p ExecMainStatus --value scylla-runner)" = 78 ] || die "the exit code of the service"
  [ "$(systemctl show -p ActiveState --value scylla-runner)" = failed ] || die "the service starts again"

  step "uninstall"
  install_sh --uninstall
  [ ! -e "$unit" ] && [ ! -e /usr/local/bin/scylla-runner ] && [ ! -e /var/lib/scylla-runner ] || die "files stay"
  ! id scylla-runner >/dev/null 2>&1 || die "the user stays"
}

test_macos() {
  local plist="$HOME/Library/LaunchAgents/com.scylla.runner.plist" uid
  uid=$(id -u)
  new_app macos

  step "a bad code changes nothing"
  expect_failure "a bad code passed" install_sh wrong-code --url "$SERVER" --binary "$RUNNER_BIN"
  [ ! -e "$plist" ] && [ ! -e "$HOME/.scylla-runner" ] || die "a bad code changed the machine"

  step "install"
  install_sh "$code" --url "$SERVER" --binary "$RUNNER_BIN"
  until_true "the runner did not connect" 30 connected
  launchctl print "gui/$uid/com.scylla.runner" >/dev/null || die "launchd does not have the runner"

  step "a job"
  run_job "$(sh_node 'echo hello-from-the-runner')" hello-from-the-runner

  step "a second install stops before any change"
  expect_failure "a second install passed" install_sh "$code" --url "$SERVER" --binary "$RUNNER_BIN"
  launchctl print "gui/$uid/com.scylla.runner" >/dev/null || die "a second install stopped the runner"

  step "update"
  install_sh --update --binary "$RUNNER_BIN"
  until_true "the runner did not come back" 45 connected

  step "uninstall"
  install_sh --uninstall
  [ ! -e "$plist" ] && [ ! -e "$HOME/.scylla-runner" ] || die "files stay"
  ! launchctl print "gui/$uid/com.scylla.runner" >/dev/null 2>&1 || die "launchd keeps the runner"
  until_true "the server still sees the runner" 30 not_connected
}

test_macos_old() {
  local plist="$HOME/Library/LaunchAgents/com.scylla.runner.plist" uid keys
  uid=$(id -u)
  new_app macos-old

  step "an install of the agent of v0.7.7"
  old_install_sh "$code" --url "$SERVER" --capacity 2
  until_true "the old agent did not connect" 30 connected
  launchctl print "gui/$uid/com.scylla.agent" >/dev/null || die "launchd does not have the old agent"
  keys=$(app_keys)

  step "an install over the old agent stops before any change"
  expect_failure "an install over the old agent passed" install_sh "$code" --url "$SERVER" --binary "$RUNNER_BIN"
  launchctl print "gui/$uid/com.scylla.agent" >/dev/null || die "the install stopped the old agent"

  step "an update replaces the old agent"
  install_sh --update --binary "$RUNNER_BIN"
  until_true "the runner did not connect" 45 connected
  launchctl print "gui/$uid/com.scylla.runner" >/dev/null || die "launchd does not have the runner"
  ! launchctl print "gui/$uid/com.scylla.agent" >/dev/null 2>&1 || die "launchd keeps the old agent"
  [ ! -e "$HOME/Library/LaunchAgents/com.scylla.agent.plist" ] && [ ! -e "$HOME/.scylla-agent" ] ||
    die "files of the old agent stay"
  [ "$(app_keys)" = "$keys" ] || die "the join changed"
  grep -A1 '<string>--capacity</string>' "$plist" | grep -q '<string>2</string>' || die "the options of the old agent are lost"
  run_job "$(sh_node 'echo after-the-old-agent')" after-the-old-agent

  step "uninstall"
  install_sh --uninstall
  [ ! -e "$plist" ] && [ ! -e "$HOME/.scylla-runner" ] || die "files stay"
}

test_linux_old() {
  local keys
  new_app linux-old

  step "an install of the agent of v0.7.7"
  old_install_sh "$code" --url "$SERVER" --capacity 2
  until_true "the old agent did not connect" 30 connected
  systemctl is-active --quiet scylla-agent || die "the old service does not run"
  keys=$(app_keys)

  step "an install over the old agent stops before any change"
  expect_failure "an install over the old agent passed" install_sh "$code" --url "$SERVER" --binary "$RUNNER_BIN"
  systemctl is-active --quiet scylla-agent || die "the install stopped the old service"

  step "an update replaces the old agent"
  install_sh --update --binary "$RUNNER_BIN"
  until_true "the runner did not connect" 30 connected
  systemctl is-active --quiet scylla-runner || die "the service does not run"
  [ "$(systemctl list-units --all --plain --no-legend 'scylla-*' | wc -l)" = 1 ] || die "the machine has more than one service"
  [ ! -e /etc/systemd/system/scylla-agent.service ] && [ ! -e /usr/local/bin/scylla-agent ] &&
    [ ! -e /var/lib/scylla-agent ] || die "files of the old agent stay"
  ! id scylla-agent >/dev/null 2>&1 || die "the user of the old agent stays"
  [ "$(app_keys)" = "$keys" ] || die "the join changed"
  grep -q -- '--capacity 2' /etc/systemd/system/scylla-runner.service || die "the options of the old agent are lost"
  [ "$(sudo stat -c '%U %a' /var/lib/scylla-runner/runner.json)" = "scylla-runner 600" ] || die "the mode of the file"
  run_job "$(sh_node 'echo after-the-old-agent')" after-the-old-agent

  step "uninstall"
  install_sh --uninstall
  [ ! -e /etc/systemd/system/scylla-runner.service ] && [ ! -e /var/lib/scylla-runner ] || die "files stay"
}

service_gone() {
  ! sc.exe query ScyllaRunner >/dev/null 2>&1
}

test_windows() {
  local exe='C:\Program Files\Scylla Runner\scylla-runner.exe' data='C:\ProgramData\scylla-runner'
  new_app windows

  step "a bad code changes nothing"
  expect_failure "a bad code passed" install_ps1 -JoinCode wrong-code -Url "$SERVER" -Binary "$(cygpath -w "$RUNNER_BIN")"
  [ ! -e "$exe" ] && [ ! -e "$data" ] || die "a bad code changed the machine"

  step "install"
  install_ps1 -JoinCode "$code" -Url "$SERVER" -Binary "$(cygpath -w "$RUNNER_BIN")"
  until_true "the runner did not connect" 30 connected
  sc.exe qc ScyllaRunner | grep -qi 'NT SERVICE\\ScyllaRunner' || die "the account of the service"

  step "a script job, with sh of Git"
  run_job "$(sh_node 'echo hello-from-the-runner; uname -s')" hello-from-the-runner

  step "a second install stops before any change"
  expect_failure "a second install passed" install_ps1 -JoinCode "$code" -Url "$SERVER" -Binary "$(cygpath -w "$RUNNER_BIN")"
  sc.exe query ScyllaRunner | grep -q RUNNING || die "a second install stopped the service"

  step "update"
  install_ps1 -Update -Binary "$(cygpath -w "$RUNNER_BIN")"
  until_true "the runner did not come back" 30 connected

  step "uninstall"
  install_ps1 -Uninstall
  [ ! -e "$exe" ] && [ ! -e "$data" ] || die "files stay"
  until_true "the service stays" 15 service_gone
}

test_windows_old() {
  local keys
  new_app windows-old

  step "an install of the service of v0.7.7"
  old_install_ps1 -JoinCode "$code" -Url "$SERVER" -Capacity 2
  until_true "the old agent did not connect" 30 connected
  sc.exe query ScyllaAgent | grep -q RUNNING || die "the old service does not run"
  keys=$(app_keys)

  step "an install over the old agent stops before any change"
  expect_failure "an install over the old agent passed" install_ps1 -JoinCode "$code" -Url "$SERVER" -Binary "$(cygpath -w "$RUNNER_BIN")"
  sc.exe query ScyllaAgent | grep -q RUNNING || die "the install stopped the old service"

  step "an update replaces the old agent"
  install_ps1 -Update -Binary "$(cygpath -w "$RUNNER_BIN")"
  until_true "the runner did not connect" 30 connected
  sc.exe query ScyllaRunner | grep -q RUNNING || die "the service does not run"
  ! sc.exe query ScyllaAgent >/dev/null 2>&1 || die "the old service stays"
  [ ! -e 'C:\Program Files\Scylla Agent' ] && [ ! -e 'C:\ProgramData\scylla-agent' ] || die "files of the old agent stay"
  [ "$(app_keys)" = "$keys" ] || die "the join changed"
  sc.exe qc ScyllaRunner | grep -q -- '--capacity 2' || die "the options of the old agent are lost"
  run_job "$(sh_node 'echo after-the-old-agent')" after-the-old-agent

  step "uninstall"
  install_ps1 -Uninstall
  [ ! -e 'C:\ProgramData\scylla-runner' ] || die "files stay"
  until_true "the service stays" 15 service_gone
}

# Git Bash changes an argument that starts with / into a path, so the switches of schtasks need MSYS_NO_PATHCONV.
user_task() {
  MSYS_NO_PATHCONV=1 schtasks.exe /query /tn "ScyllaRunner-$USERNAME" >/dev/null 2>&1
}

# The runner is an administrator, so -CurrentUser gives the install of a user with no admin rights.
test_windows_user() {
  local local_data exe data
  local_data=$(cygpath -u "$LOCALAPPDATA")
  exe="$local_data/Programs/scylla-runner/scylla-runner.exe"
  data="$local_data/scylla-runner"
  new_app windows-user

  step "a bad code changes nothing"
  expect_failure "a bad code passed" install_ps1 -JoinCode wrong-code -Url "$SERVER" -Binary "$(cygpath -w "$RUNNER_BIN")" -CurrentUser
  [ ! -e "$exe" ] && [ ! -e "$data" ] && ! user_task || die "a bad code changed the machine"

  step "install for this user"
  install_ps1 -JoinCode "$code" -Url "$SERVER" -Binary "$(cygpath -w "$RUNNER_BIN")" -CurrentUser
  until_true "the runner did not connect" 30 connected
  user_task || die "no task at the sign-in"
  service_gone || die "a service"

  step "a script job, with sh of Git"
  run_job "$(sh_node 'echo hello-from-the-runner; uname -s')" hello-from-the-runner
  grep -q 'the stream is open' "$data/runner.log" || die "no log of the runner"

  step "a second install stops before any change"
  expect_failure "a second install passed" install_ps1 -JoinCode "$code" -Url "$SERVER" -Binary "$(cygpath -w "$RUNNER_BIN")" -CurrentUser
  connected || die "a second install stopped the runner"

  step "update"
  install_ps1 -Update -Binary "$(cygpath -w "$RUNNER_BIN")"
  until_true "the runner did not come back" 30 connected

  step "uninstall"
  install_ps1 -Uninstall
  [ ! -e "$exe" ] && [ ! -e "$data" ] && ! user_task || die "files stay"
  until_true "the server still sees the runner" 30 not_connected
}

test_no_service() {
  local home
  home=$(mktemp -d)
  new_app no-service

  step "install with no service"
  HOME="$home" install_sh "$code" --url "$SERVER" --binary "$RUNNER_BIN" --no-service | tee "$home/output"
  [ -x "$home/.scylla-runner/scylla-runner" ] || die "no binary"
  [ "$(stat -c %a "$home/.scylla-runner/runner.json" 2>/dev/null || stat -f %Lp "$home/.scylla-runner/runner.json")" = 600 ] || die "the mode of the file"

  step "the printed command runs the runner"
  local command
  command=$(sed -n 's/^start the runner with: //p' "$home/output")
  # shellcheck disable=SC2086
  HOME="$home" $command &
  local runner=$!
  trap 'kill "$runner" 2>/dev/null || true' EXIT
  until_true "the runner did not connect" 30 connected

  step "a job"
  run_job "$(sh_node 'echo hello-from-the-runner')" hello-from-the-runner

  step "a second install stops"
  HOME="$home" expect_failure "a second install passed" install_sh "$code" --url "$SERVER" --binary "$RUNNER_BIN" --no-service

  step "update and uninstall"
  HOME="$home" install_sh --update --no-service --binary "$RUNNER_BIN"
  kill "$runner"
  wait "$runner" 2>/dev/null || true
  trap - EXIT
  HOME="$home" install_sh --uninstall --no-service
  [ ! -e "$home/.scylla-runner" ] || die "files stay"
  rm -rf "$home"
}

test_no_service_old() {
  local home keys command old new
  home=$(mktemp -d)
  new_app no-service-old

  step "an install of the agent of v0.7.7 with no service"
  HOME="$home" old_install_sh "$code" --url "$SERVER" --no-service | tee "$home/output"
  command=$(sed -n 's/^start the agent with: //p' "$home/output")
  # shellcheck disable=SC2086
  HOME="$home" $command &
  old=$!
  trap 'kill "$old" 2>/dev/null || true' EXIT
  until_true "the old agent did not connect" 30 connected
  keys=$(app_keys)

  step "an update replaces the old agent"
  HOME="$home" install_sh --update --no-service --binary "$RUNNER_BIN" | tee "$home/output"
  kill "$old"
  wait "$old" 2>/dev/null || true
  [ ! -e "$home/.scylla-agent" ] || die "files of the old agent stay"
  [ -e "$home/.scylla-runner/runner.json" ] || die "no file of the runner"
  command=$(sed -n 's/^start the runner with: //p' "$home/output")
  # shellcheck disable=SC2086
  HOME="$home" $command &
  new=$!
  trap 'kill "$new" 2>/dev/null || true' EXIT
  until_true "the runner did not connect" 30 connected
  [ "$(app_keys)" = "$keys" ] || die "the join changed"
  run_job "$(sh_node 'echo after-the-old-agent')" after-the-old-agent
  kill "$new"
  wait "$new" 2>/dev/null || true
  trap - EXIT
  HOME="$home" install_sh --uninstall --no-service
  rm -rf "$home"
}

app_runtime() {
  api scylla.apps.v1.AppService/GetApp "$(jq -n --arg a "$app" '{appId: {value: $a}}')" | jq -r '.app.host.containerRuntime // ""'
}

# RUNNER_IMAGE is the image of the runner. The server is on the loopback, so the runner uses the host network.
test_docker() {
  new_app docker-shell
  step "the shell runner"
  docker run -d --name scylla-runner --restart unless-stopped --network host -e SCYLLA_URL="$SERVER" -e SCYLLA_JOIN_CODE="$code" \
    -v scylla-runner:/var/lib/scylla-agent "$RUNNER_IMAGE" >/dev/null
  until_true "the runner did not connect" 30 connected
  [ -z "$(app_runtime)" ] || die "the shell runner has a runtime"
  run_job "$(sh_node 'echo hello-from-the-image; id -u; git --version; bash --version')" hello-from-the-image

  step "tini is PID 1 and reaps the processes that a job leaves"
  [ "$(docker exec scylla-runner cat /proc/1/comm)" = tini ] || die "PID 1 of the image is not tini"
  run_job "$(sh_node '(sleep 1 &); echo an-orphan-process')" an-orphan-process
  sleep 3
  [ -z "$(docker exec scylla-runner sh -c 'grep -ls "^State:[[:space:]]*Z" /proc/[0-9]*/status')" ] ||
    die "a process of the job stays a zombie"

  step "a restart and an update use no code"
  docker restart scylla-runner >/dev/null
  until_true "the runner did not come back" 30 connected
  docker rm -f scylla-runner >/dev/null
  docker run -d --name scylla-runner --restart unless-stopped --network host -v scylla-runner:/var/lib/scylla-agent "$RUNNER_IMAGE" >/dev/null
  until_true "the runner did not come back" 30 connected
  docker rm -f scylla-runner >/dev/null
  docker volume rm scylla-runner >/dev/null
  until_true "the server still sees the runner" 30 not_connected

  new_app docker-socket
  step "the runner with container steps"
  sudo install -d -o 10001 -g 10001 -m 700 /var/lib/scylla-agent
  docker run -d --name scylla-runner --restart unless-stopped --network host --group-add "$(stat -c %g /var/run/docker.sock)" \
    -e SCYLLA_URL="$SERVER" -e SCYLLA_JOIN_CODE="$code" -e SCYLLA_RUNNER_CONTAINER_RUNTIME=docker \
    -v /var/run/docker.sock:/var/run/docker.sock -v /var/lib/scylla-agent:/var/lib/scylla-agent "$RUNNER_IMAGE" >/dev/null
  until_true "the runner did not connect" 30 connected
  [ "$(app_runtime)" = docker ] || die "the runner has no runtime"
  run_job "$(jq -n '{id: "step", timeoutSeconds: 180, container: {image: "alpine:3.22"},
    script: {source: "mkdir sub; echo from-a-container > sub/file.txt; cat sub/file.txt; id -u"}}')" from-a-container

  step "the work folder goes, with a file of root in it"
  work_is_empty() {
    [ -z "$(sudo ls -A /var/lib/scylla-agent/work 2>/dev/null)" ]
  }
  until_true "the work folder stays" 15 work_is_empty
  docker rm -f scylla-runner >/dev/null
  sudo rm -rf /var/lib/scylla-agent
}

setup
serve_scripts
"test_${mode//-/_}"
echo "PASSED: $mode"
