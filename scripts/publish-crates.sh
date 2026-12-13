#!/usr/bin/env bash
# Publishes scylla-proto, then scylla-runner-sdk, on crates.io. Each argument goes to cargo publish:
# --dry-run (or -n) only checks, and -p scylla-runner-sdk publishes only that crate. Needs the
# submodule proto and protoc: the bundle of scylla-proto (the generated code, the descriptors and
# the protos) comes from a build in the workspace. A dry run with no token then builds and verifies
# the packages with no protoc. Only after it, a real publish uploads with the token and --no-verify,
# so no code of a dependency runs with the token. The bundle is not in git, so cargo needs
# --allow-dirty, and the script checks the rest of the tree itself. It deletes the bundle at its end.
set -euo pipefail
cd "$(dirname "$0")/.."

bundle=scylla-proto/bundle
trap 'rm -rf "$bundle"' EXIT
rm -rf "$bundle"

packages=(-p scylla-proto -p scylla-runner-sdk)
args=()
dry=
for a in "$@"; do
  case $a in
    --dry-run|-n) dry=1 ;;
    -p|-p*|--package|--package=*) packages=(); args+=("$a") ;;
    *) args+=("$a") ;;
  esac
done

if [[ -z $dry ]] && [[ -n "$(git status --porcelain -- Cargo.toml Cargo.lock proto scylla-proto scylla-runner-sdk)" ]]; then
  echo "publish-crates: commit the changes first" >&2
  exit 1
fi

cargo clean --locked -p scylla-proto
out=$(env -u CARGO_REGISTRY_TOKEN cargo build --locked -p scylla-proto --message-format=json \
  | grep '"reason":"build-script-executed"' \
  | grep '"package_id":"[^"]*scylla-proto#' \
  | sed -n 's/.*"out_dir":"\([^"]*\)".*/\1/p')
test -d "$out"

mkdir -p "$bundle/out" "$bundle/proto"
cp "$out"/*.rs "$out"/scylla_descriptors.bin "$bundle/out/"
(cd proto && find scylla google -name '*.proto' | tar -cf - -T -) | tar -xf - -C "$bundle/proto"

publish=(cargo publish --locked ${packages[@]+"${packages[@]}"} --allow-dirty ${args[@]+"${args[@]}"})
env -u CARGO_REGISTRY_TOKEN PROTOC=/nonexistent/protoc "${publish[@]}" --dry-run
if [[ -z $dry ]]; then
  "${publish[@]}" --no-verify
fi
