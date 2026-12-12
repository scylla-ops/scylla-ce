#!/bin/sh
# Installs the Scylla runner on Linux or macOS, joins its App, and starts it as a service.
#
#   curl -fsSL <server>/install.sh | sh -s -- <join-code> --url <server> [options]
#   curl -fsSL <server>/install.sh | sh -s -- --update
#   curl -fsSL <server>/install.sh | sh -s -- --uninstall
#
# Options:
#   --url <url>                 the address of the server for this machine
#   --capacity <n>              the largest number of jobs at the same time (default 1)
#   --container-runtime <name>  auto, docker, podman, or none (default auto)
#   --no-service                no sudo and no service: all files in ~/.scylla-runner
#   --binary <file>             use this binary and download nothing
#   --force                     replace the file of a machine that joined before, with a new key
#
# On Linux with the service, the script adds the user scylla-runner to the group docker when this
# group exists. The group docker gives root rights on the machine. --container-runtime none skips it.
#
# SCYLLA_RUNNER_DOWNLOADS_URL replaces the folder of the downloads.
set -eu

SCYLLA_URL='@SCYLLA_URL@'
VERSION='@SCYLLA_VERSION@'
MIN_PROTOCOL='@MIN_PROTOCOL@'
CURRENT_PROTOCOL='@CURRENT_PROTOCOL@'
DEFAULT_DOWNLOADS='@DOWNLOADS_URL@'
DOWNLOADS="${SCYLLA_RUNNER_DOWNLOADS_URL:-${SCYLLA_AGENT_DOWNLOADS_URL:-$DEFAULT_DOWNLOADS}}"
SYSTEM_USER=scylla-runner
LABEL=com.scylla.runner
UNIT=/etc/systemd/system/scylla-runner.service
OLD_USER=scylla-agent
OLD_LABEL=com.scylla.agent
OLD_UNIT=/etc/systemd/system/scylla-agent.service

fail() {
  echo "scylla-runner install: $*" >&2
  exit 1
}

parse() {
  action=install
  code=""
  url=""
  binary=""
  capacity=1
  runtime=auto
  service=1
  force=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --url | --binary | --capacity | --container-runtime)
        [ $# -ge 2 ] || fail "$1 needs a value"
        case "$1" in
          --url) url=$2 ;;
          --binary) binary=$2 ;;
          --capacity) capacity=$2 ;;
          *) runtime=$2 ;;
        esac
        shift 2
        ;;
      --no-service)
        service=0
        shift
        ;;
      --force)
        force=1
        shift
        ;;
      --update | --uninstall)
        action=${1#--}
        shift
        ;;
      -*) fail "unknown option $1" ;;
      *)
        [ -z "$code" ] || fail "give one join code only"
        code=$1
        shift
        ;;
    esac
  done
  case "$capacity" in '' | *[!0-9]* | 0) fail "--capacity needs a number from 1" ;; esac
  case "$runtime" in '' | *[!a-z0-9_-]*) fail "--container-runtime needs a name, for example docker" ;; esac
  if [ "$action" = install ]; then
    [ -n "$code" ] || fail "give the join code of the app: sh -s -- <join-code> --url <server>"
    url=${url:-$SCYLLA_URL}
    case "$url" in http://* | https://*) ;; *) fail "--url needs an address with http:// or https://" ;; esac
  else
    [ -z "$code" ] || fail "--$action needs no join code"
  fi
}

find_target() {
  os=$(uname -s)
  arch=$(uname -m)
  case "$arch" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) fail "no build for the CPU $arch" ;;
  esac
  case "$os" in
    Linux) target="$arch-unknown-linux-musl" ;;
    Darwin) target="$arch-apple-darwin" ;;
    *) fail "no build for $os; on Windows, use install.ps1" ;;
  esac
}

# On Linux, --update and --uninstall find a runner that has no service in ~/.scylla-runner.
find_folders() {
  SUDO=""
  user=""
  if [ "$os" = Linux ] && [ "$action" != install ] && [ ! -e "$UNIT" ] && [ ! -e "$OLD_UNIT" ] &&
    [ ! -e /usr/local/bin/scylla-runner ] && [ ! -e /usr/local/bin/scylla-agent ] &&
    { [ -e "${HOME:-}/.scylla-runner/scylla-runner" ] || [ -e "${HOME:-}/.scylla-agent/scylla-agent" ]; }; then
    service=0
  fi
  if [ "$service" = 0 ] || [ "$os" = Darwin ]; then
    data="${HOME:?set HOME to your home folder}/.scylla-runner"
    bin="$data/scylla-runner"
    old_data="$HOME/.scylla-agent"
    old_bin="$old_data/scylla-agent"
  else
    data=/var/lib/scylla-runner
    bin=/usr/local/bin/scylla-runner
    old_data=/var/lib/scylla-agent
    old_bin=/usr/local/bin/scylla-agent
    user=$SYSTEM_USER
    if [ "$(id -u)" -ne 0 ]; then
      command -v sudo >/dev/null 2>&1 || fail "run as root or install sudo, or add --no-service"
      SUDO=sudo
    fi
  fi
  config="$data/runner.json"
  old_config="$old_data/agent.json"
  domain="gui/$(id -u)"
  plist="${HOME:-}/Library/LaunchAgents/$LABEL.plist"
  old_plist="${HOME:-}/Library/LaunchAgents/$OLD_LABEL.plist"
  flags="--capacity $capacity"
  if [ "$runtime" != auto ]; then
    flags="$flags --container-runtime $runtime"
  fi
}

check_system() {
  if [ "$os" = Darwin ] && [ "$service" = 1 ]; then
    [ "$(id -u)" -ne 0 ] || fail "run this as your user, not as root: the runner is a LaunchAgent of your user"
    launchctl print "$domain" >/dev/null 2>&1 ||
      fail "launchd has no session for this user. Sign in on the Mac and run this in Terminal, or add --no-service"
  fi
  if [ -n "$user" ] && [ "$action" != uninstall ] && ! id "$user" >/dev/null 2>&1; then
    command -v useradd >/dev/null 2>&1 || fail "no useradd on this machine. Make the user $user, or add --no-service"
  fi
}

download() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$1" -o "$2"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$2" "$1"
  else
    fail "install curl or wget"
  fi
}

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

get_binary() {
  if [ -n "$binary" ]; then
    [ -f "$binary" ] || fail "$binary does not exist"
    cp "$binary" "$tmp/scylla-runner"
    chmod 755 "$tmp/scylla-runner"
  else
    archive="scylla-runner-$target.tar.gz"
    echo "downloading scylla-runner $VERSION for $target"
    download "$DOWNLOADS/$archive" "$tmp/$archive" || fail "the download of $DOWNLOADS/$archive failed"
    download "$DOWNLOADS/SHA256SUMS" "$tmp/SHA256SUMS" || fail "the download of the checksums failed"
    expected=$(awk -v file="$archive" '$2 == file || $2 == "*" file { print $1 }' "$tmp/SHA256SUMS")
    [ -n "$expected" ] || fail "no checksum for $archive"
    [ "$expected" = "$(sha256 "$tmp/$archive")" ] || fail "the checksum of $archive does not match"
    tar -xzf "$tmp/$archive" -C "$tmp"
  fi
  found=$("$tmp/scylla-runner" --version 2>/dev/null) ||
    fail "the binary does not run from $tmp. It is for another system, or TMPDIR must be a folder that runs programs"
  protocol=$("$tmp/scylla-runner" --protocol 2>/dev/null) || protocol=0
  case "$protocol" in '' | *[!0-9]*) protocol=0 ;; esac
  if [ "$protocol" -lt "$MIN_PROTOCOL" ]; then
    fail "$found has the runner protocol $protocol, and the server needs at least $MIN_PROTOCOL. Use a newer runner"
  fi
  if [ "$protocol" -lt "$CURRENT_PROTOCOL" ]; then
    echo "warning: $found has the runner protocol $protocol, and the server has $CURRENT_PROTOCOL. The runner gets only the jobs that it can run" >&2
  fi
}

stop_service() {
  if [ -n "$user" ] && [ -e "$UNIT" ]; then
    $SUDO systemctl stop scylla-runner >/dev/null 2>&1 || true
  elif [ "$os" = Darwin ] && [ -e "$plist" ]; then
    launchctl bootout "$domain/$LABEL" >/dev/null 2>&1 || true
  fi
}

old_flags() {
  if [ -n "$user" ] && [ -e "$OLD_UNIT" ]; then
    sed -n 's/^ExecStart=.* --workspace-root [^ ]* *//p' "$OLD_UNIT"
  elif [ "$os" = Darwin ] && [ -e "$old_plist" ]; then
    sed -n 's|^<string>\(.*\)</string>$|\1|p' "$old_plist" |
      awk 'keep { printf "%s ", $0; next } $0 == "--workspace-root" { getline; keep = 1 }'
  fi
}

stop_old() {
  if [ -n "$user" ] && [ -e "$OLD_UNIT" ]; then
    $SUDO systemctl disable --now scylla-agent >/dev/null 2>&1 || true
  elif [ "$os" = Darwin ] && [ -e "$old_plist" ]; then
    launchctl bootout "$domain/$OLD_LABEL" >/dev/null 2>&1 || true
  fi
}

remove_old() {
  if [ -n "$user" ]; then
    if [ -e "$OLD_UNIT" ]; then
      $SUDO rm -f "$OLD_UNIT"
      $SUDO systemctl daemon-reload >/dev/null 2>&1 || true
    fi
    $SUDO rm -f "$old_bin"
    $SUDO rm -rf "$old_data"
    if id "$OLD_USER" >/dev/null 2>&1; then
      $SUDO userdel "$OLD_USER" || echo "warning: the user $OLD_USER stays. Remove it with: userdel $OLD_USER" >&2
    fi
  else
    rm -f "$old_plist"
    rm -rf "$old_data"
  fi
}

replace_runner() {
  if [ -n "$user" ]; then
    make_user
  fi
  stop_service
  stop_old
  put_files
  remove_old
  start_service
}

replace_old() {
  stop_old
  if $SUDO test -L "$old_config" || ! $SUDO test -f "$old_config"; then
    fail "$old_config is not a regular file, so the script does not read it. Join again with a new code and --force"
  fi
  if [ -z "$user" ]; then
    cat "$old_config" >"$tmp/runner.json"
  elif command -v runuser >/dev/null 2>&1; then
    $SUDO runuser -u "$OLD_USER" -- cat -- "$old_config" >"$tmp/runner.json"
  else
    $SUDO su -s /bin/sh -c "cat -- '$old_config'" "$OLD_USER" >"$tmp/runner.json"
  fi
  found_flags=$(old_flags)
  if [ -n "$found_flags" ]; then
    flags=${found_flags% }
  fi
  case " $flags " in *" --container-runtime none "*) runtime=none ;; esac
  if [ "$os" = Darwin ] && [ ! -e "$old_plist" ]; then
    service=0
  fi
  replace_runner
  echo "the runner replaced the old agent of this machine, with the same join"
}

make_user() {
  if ! id "$user" >/dev/null 2>&1; then
    $SUDO useradd --system --home-dir "$data" --shell /usr/sbin/nologin "$user"
  fi
  if [ "$runtime" != none ] && getent group docker >/dev/null 2>&1; then
    $SUDO usermod -aG docker "$user"
    echo "the user $user is in the group docker, which gives root rights on this machine"
  fi
}

put_files() {
  if [ -n "$user" ]; then
    $SUDO install -d -m 700 -o "$user" "$data" "$data/work"
    $SUDO install -m 755 "$tmp/scylla-runner" "$bin"
    $SUDO install -m 600 -o "$user" "$tmp/runner.json" "$config"
  else
    mkdir -p "$data/work"
    chmod 700 "$data"
    install -m 755 "$tmp/scylla-runner" "$bin"
    install -m 600 "$tmp/runner.json" "$config"
  fi
}

run_command() {
  echo "$bin --config $config run --workspace-root $data/work $flags"
}

start_systemd() {
  if ! command -v systemctl >/dev/null 2>&1 || [ ! -d /run/systemd/system ]; then
    echo "no systemd: start the runner as $user with: $(run_command)"
    return
  fi
  $SUDO tee "$UNIT" >/dev/null <<EOF
[Unit]
Description=Scylla runner
Wants=network-online.target
After=network-online.target

[Service]
User=$user
ExecStart=$(run_command)
Restart=always
RestartSec=5
RestartPreventExitStatus=78

[Install]
WantedBy=multi-user.target
EOF
  $SUDO systemctl daemon-reload
  $SUDO systemctl enable --now scylla-runner
  echo "the runner runs: systemctl status scylla-runner, journalctl -u scylla-runner -f"
}

start_launchd() {
  mkdir -p "$(dirname "$plist")"
  {
    echo '<?xml version="1.0" encoding="UTF-8"?>'
    echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
    echo '<plist version="1.0"><dict>'
    echo "<key>Label</key><string>$LABEL</string>"
    echo '<key>ProgramArguments</key><array>'
    for argument in $(run_command); do
      echo "<string>$argument</string>"
    done
    echo '</array>'
    echo '<key>EnvironmentVariables</key><dict><key>PATH</key>'
    echo '<string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string></dict>'
    echo '<key>RunAtLoad</key><true/><key>KeepAlive</key><true/>'
    echo '<key>ThrottleInterval</key><integer>60</integer>'
    echo "<key>StandardOutPath</key><string>$data/runner.log</string>"
    echo "<key>StandardErrorPath</key><string>$data/runner.log</string>"
    echo '</dict></plist>'
  } >"$plist"
  attempt=0
  until launchctl bootstrap "$domain" "$plist" 2>/dev/null; do
    attempt=$((attempt + 1))
    [ "$attempt" -lt 5 ] || fail "launchd did not start the runner. The machine joined. Try: launchctl bootstrap $domain $plist"
    sleep 1
  done
  echo "the runner runs: launchctl print $domain/$LABEL, tail -f $data/runner.log"
}

start_service() {
  if [ "$service" = 0 ]; then
    echo "start the runner with: $(run_command)"
  elif [ "$os" = Linux ]; then
    start_systemd
  else
    start_launchd
  fi
}

install_runner() {
  joined=$config
  if ! $SUDO test -e "$config"; then
    joined=$old_config
  fi
  if [ "$force" = 0 ] && $SUDO test -e "$joined"; then
    fail "$joined exists, so this machine joined before. --update replaces the binary and keeps the key. --force makes a new key"
  fi
  get_binary
  "$tmp/scylla-runner" --config "$tmp/runner.json" join "$url" "$code" >/dev/null ||
    fail "the join failed, and this machine did not change"
  echo "the machine joined $url"
  if [ "$force" = 1 ] && $SUDO test -e "$joined"; then
    echo "the old key stays on the App until you revoke it"
  fi
  replace_runner
}

update_runner() {
  $SUDO test -e "$config" || $SUDO test -e "$old_config" ||
    fail "$config does not exist, so this machine did not join. Give a join code"
  get_binary
  if ! $SUDO test -e "$config"; then
    replace_old
    return
  fi
  stop_old
  remove_old
  if [ -n "$user" ]; then
    $SUDO install -m 755 "$tmp/scylla-runner" "$bin"
  else
    install -m 755 "$tmp/scylla-runner" "$bin"
  fi
  if [ -n "$user" ] && [ -e "$UNIT" ]; then
    $SUDO systemctl restart scylla-runner
    echo "the runner runs $found"
  elif [ "$os" = Darwin ] && [ -e "$plist" ]; then
    launchctl kickstart -k "$domain/$LABEL"
    echo "the runner runs $found"
  else
    echo "$bin is now $found. Start the runner again"
  fi
}

uninstall_runner() {
  stop_service
  stop_old
  remove_old
  if [ -n "$user" ]; then
    if [ -e "$UNIT" ]; then
      $SUDO systemctl disable scylla-runner >/dev/null 2>&1 || true
      $SUDO rm -f "$UNIT"
      $SUDO systemctl daemon-reload
    fi
    $SUDO rm -f "$bin"
    $SUDO rm -rf "$data"
    if id "$user" >/dev/null 2>&1; then
      $SUDO userdel "$user" || echo "warning: the user $user stays. Remove it with: userdel $user" >&2
    fi
  else
    if [ "$os" = Darwin ]; then
      rm -f "$plist"
    fi
    rm -rf "$data"
  fi
  echo "the runner left this machine. Its key stays on the server until you revoke it or delete the runner"
}

main() {
  parse "$@"
  find_target
  find_folders
  check_system
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  case "$action" in
    install) install_runner ;;
    update) update_runner ;;
    uninstall) uninstall_runner ;;
  esac
}

main "$@"
