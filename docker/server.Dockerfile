# The image of the server of the Community edition, ghcr.io/scylla-ops/scylla-ce. It holds the web
# app of the submodule `web`: one port serves the web app and the API. deploy/compose.yaml runs it
# with Postgres and SpiceDB. Build it from the root of this repository, with the submodules:
#   git submodule update --init --recursive
#   docker build -f docker/server.Dockerfile --build-arg SCYLLA_BUILD=$(git rev-parse HEAD) -t scylla-ce:<version> .
# The server and the web app report their versions with the commit of SCYLLA_BUILD
# (0.7.6+240da00), or with +dev when it is empty. Only the release workflow sets
# SCYLLA_RELEASE=true: then the versions are bare.

# The build has no VITE_API_URL, so the web app calls the origin that serves it. The web app is
# the same for each architecture, so it builds one time, on the platform of the builder.
FROM --platform=$BUILDPLATFORM node:22-bookworm-slim AS web
RUN corepack enable
WORKDIR /web
COPY web/ .
RUN pnpm install --frozen-lockfile
# After the install, so that a new commit does not install the packages again.
ARG SCYLLA_BUILD=""
ARG SCYLLA_RELEASE=""
RUN pnpm build

FROM rust:1.97-bookworm AS build
RUN apt-get update \
 && apt-get install -y --no-install-recommends protobuf-compiler libprotobuf-dev clang mold \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
# sqlx keeps the checksum of the bytes of each migration: a CR stops the server on a database with the LF file.
RUN crlf=$(grep -rlU "$(printf '\r')" scylla-core/migrations); \
    if [ -n "$crlf" ]; then printf 'These migrations have a CR, check them out with LF:\n%s\n' "$crlf" >&2; exit 1; fi
COPY --from=web /web/dist web/dist
ENV SQLX_OFFLINE=true
ARG SCYLLA_BUILD=""
ARG SCYLLA_RELEASE=""
RUN cargo build --release --locked -p scylla-ce

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home /nonexistent --shell /usr/sbin/nologin scylla
COPY --from=build /src/target/release/scylla-ce /usr/local/bin/scylla-ce
USER scylla
ENV SCYLLA_BIND_ADDR=0.0.0.0:8080 \
    SCYLLA_LOG_FORMAT=json
EXPOSE 8080
LABEL org.opencontainers.image.source=https://github.com/scylla-ops/scylla-ce \
      org.opencontainers.image.title=scylla-ce \
      org.opencontainers.image.description="The server of the Scylla Community edition, with its web app."
ENTRYPOINT ["scylla-ce"]
CMD ["serve"]
