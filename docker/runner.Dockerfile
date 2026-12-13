# The image of the runner. At its first start it joins its App with SCYLLA_URL and
# SCYLLA_JOIN_CODE, and keeps its file in the volume /var/lib/scylla-agent; then it runs the jobs.
# It runs no container step unless SCYLLA_RUNNER_CONTAINER_RUNTIME is docker and the socket of a
# daemon is mounted. The user has a fixed id, because a host folder can belong to it. tini is PID 1:
# it reaps the processes that the jobs leave, and it sends the stop signals to the runner.
# The build context has the Linux binaries in dist/linux-amd64 and dist/linux-arm64.
FROM debian:trixie-slim
ARG TARGETARCH
RUN apt-get update \
    && apt-get install -y --no-install-recommends bash ca-certificates docker-cli git tini \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 scylla-runner \
    && useradd --system --uid 10001 --gid 10001 --create-home --home-dir /var/lib/scylla-agent --shell /usr/sbin/nologin scylla-runner
COPY --chmod=0755 dist/linux-${TARGETARCH}/scylla-runner /usr/local/bin/scylla-runner
USER scylla-runner
ENV SCYLLA_AGENT_CONFIG=/var/lib/scylla-agent/agent.json \
    SCYLLA_AGENT_WORKSPACE_ROOT=/var/lib/scylla-agent/work \
    SCYLLA_AGENT_CONTAINER_RUNTIME=none
VOLUME ["/var/lib/scylla-agent"]
ENTRYPOINT ["/usr/bin/tini", "--", "scylla-runner"]
CMD ["run"]
