#!/bin/sh
# Builds the image of the server, ghcr.io/scylla-ops/scylla-ce, of a tag v*, for each platform of
# PLATFORMS, and pushes it. .scylla/pipelines/server-image.yaml runs it on a Scylla runner.
#
# The tag: RELEASE_TAG, else SCYLLA_GIT_TAG (the tag of a tag event). With RELEASE_TAG, the code
# comes from that tag, and the Dockerfile from the checkout: so the head of main can build the
# image of a tag from before this script (a trigger with the input RELEASE_TAG, then Fire now).
# The image tags: <version>, then <major>.<minor> only for the last patch of that minor version,
# and latest only for the last version. A tag with a `-` gets its own image tag only.
#
# Needs: git, docker with buildx, a builder for each platform of PLATFORMS (QEMU for the platforms
# of other architectures) that can push a multi-platform image, and GHCR_USER and GHCR_TOKEN (a
# token with the scope write:packages). The login goes to a temporary Docker config only.
set -eu

image=${IMAGE:-ghcr.io/scylla-ops/scylla-ce}
platforms=${PLATFORMS:-linux/amd64,linux/arm64}
repo=${REPO_URL:-https://github.com/scylla-ops/scylla-ce.git}
tag=${RELEASE_TAG:-${SCYLLA_GIT_TAG:-}}
here=$(pwd)
work=$(mktemp -d)
src=$here

# Remove the temporary folders, the worktree of the tag and the login at the end.
cleanup() {
  if [ "$src" != "$here" ]; then git -C "$here" worktree remove --force "$src" >/dev/null 2>&1 || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

# Refuse a run with no tag, or with a tag that is not a version.
if ! printf '%s\n' "$tag" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$'; then
  echo "server-image: no version tag (RELEASE_TAG or the tag of the event): '$tag'" >&2
  exit 1
fi
version=${tag#v}
minor=$(printf '%s\n' "$version" | cut -d. -f1-2)

# Take the code of the tag: the checkout for a tag event, else a worktree of the tag.
if [ -n "${RELEASE_TAG:-}" ]; then
  git fetch -q --depth 1 "$repo" "+refs/tags/$tag:refs/tags/$tag"
  src=$work/src
  git worktree add -q --detach "$src" "refs/tags/$tag"
fi
git -C "$src" submodule update -q --init --recursive
sha=$(git -C "$src" rev-parse HEAD)

# Refuse a tag that is not the version of the workspace.
workspace=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$src/Cargo.toml" | head -n 1)
if [ "$workspace" != "$version" ]; then
  echo "server-image: the tag $tag is not the version of the workspace ($workspace)" >&2
  exit 1
fi

# Choose the image tags from the release tags of the repository.
releases=$(git ls-remote --tags --refs "$repo" 'v*' | sed 's|.*refs/tags/||' \
  | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V)
tags="$image:$version"
case $version in
  *-*) ;;
  *)
    last_patch=$(printf '%s\n' "$releases" | grep -F "v$minor." | tail -n 1)
    if [ "$last_patch" = "$tag" ]; then tags="$tags $image:$minor"; fi
    if [ "$(printf '%s\n' "$releases" | tail -n 1)" = "$tag" ]; then tags="$tags $image:latest"; fi
    ;;
esac
echo "server-image: $tag ($sha) for $platforms, tags: $tags"

# Sign in to the registry in a temporary Docker config, with the plugins of the runner.
plugins=${DOCKER_CONFIG:-$HOME/.docker}/cli-plugins
export DOCKER_CONFIG=$work/docker
mkdir -p "$DOCKER_CONFIG"
if [ -d "$plugins" ]; then ln -s "$plugins" "$DOCKER_CONFIG/cli-plugins"; fi
printf '%s' "$GHCR_TOKEN" | docker login ghcr.io -u "$GHCR_USER" --password-stdin >/dev/null

# Build each platform and push one image for all of them.
set --
for t in $tags; do set -- "$@" -t "$t"; done
docker buildx build --platform "$platforms" -f "$here/docker/server.Dockerfile" \
  --build-arg SCYLLA_BUILD="$sha" --build-arg SCYLLA_RELEASE=true \
  --label org.opencontainers.image.version="$version" \
  --label org.opencontainers.image.revision="$sha" \
  "$@" --push "$src"

# Check that each platform of the pushed image starts and reports the version.
docker buildx imagetools inspect "$image:$version"
for platform in $(printf '%s' "$platforms" | tr ',' ' '); do
  out=$(docker run --rm --pull always --platform "$platform" "$image:$version" --version)
  echo "$platform: $out"
  if [ "${out##* }" != "$version" ]; then
    echo "server-image: $platform reports '$out', not $version" >&2
    exit 1
  fi
done
