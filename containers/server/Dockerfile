# syntax=docker/dockerfile:1.7
# wxlike-server production image.
#
# Invariants enforced by containers/server/verify-image.sh in CI:
#   * runtime user is numeric and non-root (10001);
#   * the process starts with a read-only root filesystem (only /data is a
#     volume, /tmp is a tmpfs);
#   * no secret value is baked into an image layer or ENV;
#   * /health is the liveness probe, SIGTERM is the graceful-stop signal.
#
# Build from the repository root:
#   docker build -f containers/server/Dockerfile \
#     --build-arg GIT_REVISION=$(git rev-parse HEAD) -t wxlike-server:dev .

ARG RUST_IMAGE=rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97
FROM ${RUST_IMAGE} AS build

ARG GIT_REVISION=unknown
WORKDIR /src
ENV CARGO_NET_RETRY=5 \
    CARGO_TERM_COLOR=always

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY server ./server
COPY scripts ./scripts
# Plan B B1A-DDL：身份/发布等 crate 在编译期用 include_str! 嵌进根 migrations/ 下的
# DDL（server/src/identity_mount/mod.rs 等）。context 里少了 migrations/，cargo build
# 会在编译期报 couldn't read …/migrations/*.sql（与 media 的 schema/ 同性质）。
COPY migrations ./migrations
# platform 启动校验在编译期 include_str! 读取割接导入器 reviewed catalog 夹具快照。
COPY composition/data-import/inventory ./composition/data-import/inventory
# 见根 Dockerfile 里同一条的注释：media 的 DDL 由 include_str! 从 schema/ 嵌进
# 二进制，context 里没有它就会在编译 wxlike-media 时报 couldn't read …0001_media.sql。
COPY schema ./schema

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --locked --release -p wxlike-server --features redis && \
    cp target/release/wxlike-server /usr/local/bin/wxlike-server

# 运行阶段基础镜像：trixie-slim（2026-12-14 服务器 Trivy 取证）。
# 旧 bookworm-slim@99c0b25c 上 sqlite3 CVE-2025-7458（affected，无 FixedVersion）
# 与 zlib CVE-2023-45853（will_not_fix）在 bookworm 内无法消除；trixie 下 CRITICAL=0。
# 完整证据、兼容性评估与 HIGH 例外台账见 docs/security/image-vuln-triage.md。
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

ARG GIT_REVISION=unknown
ARG WXLIKE_VERSION=0.1.0

LABEL org.opencontainers.image.title="wxlike-server" \
      org.opencontainers.image.description="wxlike platform HTTP API and QUIC hub" \
      org.opencontainers.image.source="https://github.com/bear20252026/wxlike" \
      org.opencontainers.image.revision="${GIT_REVISION}" \
      org.opencontainers.image.version="${WXLIKE_VERSION}" \
      org.opencontainers.image.licenses="AGPL-3.0-only"

# 运行依赖定向升级：trixie 上 CVE-2026-136270（libc6/libc-bin→deb13u6）与
# CVE-2026-124851（libzstd1→deb13u1）已有 FixedVersion，只用 --only-upgrade 抬这 5 个包，
# 其余台账包的版本不动（例外台账按 CVE+包+版本精确匹配，不能顺手 bump）。
# CVE-2026-150246（login.defs/passwd→deb13u1）已有 FixedVersion，定向升级。
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates curl sqlite3 tini \
    && apt-get install -y --no-install-recommends --only-upgrade libc6 libc-bin libzstd1 login.defs passwd \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 wxlike \
    && useradd --uid 10001 --gid 10001 --no-create-home --shell /usr/sbin/nologin wxlike \
    && install -d -o 10001 -g 10001 -m 0750 /data /data/media

COPY --from=build /usr/local/bin/wxlike-server /usr/local/bin/wxlike-server

ENV WXLIKE_DB=/data/wxlike.db \
    WXLIKE_MEDIA_DIR=/data/media \
    WXLIKE_HTTP=0.0.0.0:8099 \
    WXLIKE_QUIC=0.0.0.0:9443 \
    WXLIKE_SHUTDOWN_GRACE=25 \
    WXLIKE_LOG=info

USER 10001:10001
EXPOSE 8099 9443/udp
VOLUME ["/data"]

HEALTHCHECK --interval=10s --timeout=3s --start-period=20s --retries=6 \
    CMD ["curl", "-fsS", "http://127.0.0.1:8099/health"]

STOPSIGNAL SIGTERM
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/wxlike-server"]
