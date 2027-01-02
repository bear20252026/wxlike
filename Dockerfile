# wxlike-server image (WP-13) — the docker-compose development variant.
#
# The CI/release image is containers/server/Dockerfile (checked by
# containers/server/verify-image.sh and the `image` CI job); this root
# Dockerfile stays aligned with it on the runtime security invariants:
#   * build stage pinned to the workspace toolchain image rust:1.97.1-bookworm;
#   * `cargo build --locked` — the image must never depend on lockfile drift;
#   * numeric non-root runtime user (10001), same as the verified image;
#   * runtime base debian:trixie-slim (same pinned digest as the release image),
#     sqlite3 + tini installed, and the same --only-upgrade targeted CVE patches;
#   * tini as PID 1 (ENTRYPOINT) + STOPSIGNAL SIGTERM for graceful shutdown;
#   * HEALTHCHECK against the existing /health endpoint (the server also
#     serves /metrics; there is no /healthz — probe one of the real ones).
#
# Retained dev-variant differences (intentional; do not "align" away):
#   * build stage keeps WORKDIR /wxlike + a plain `cargo build` (no BuildKit
#     cache mounts) and copies from /wxlike/target/release; the release image
#     uses WORKDIR /src + cache mounts + `cp` to /usr/local/bin;
#   * no OCI LABEL / GIT_REVISION / WXLIKE_VERSION ARGs (release metadata);
#   * minimal runtime ENV (no WXLIKE_SHUTDOWN_GRACE / WXLIKE_LOG production tuning).
# Build includes the `redis` feature so compose can run the Streams backend.
FROM rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97 AS build
WORKDIR /wxlike
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY server server
COPY scripts scripts
# Plan B B1A-DDL：身份等 crate 在编译期用 include_str! 嵌进根 migrations/ 下的 DDL
# （server/src/identity_mount/mod.rs）。context 里少了 migrations/，cargo build 会在
# 编译期报 couldn't read …/migrations/*.sql。
COPY migrations migrations
# platform 启动校验在编译期 include_str! 读取割接导入器 reviewed catalog 夹具快照。
COPY composition/data-import/inventory ./composition/data-import/inventory
# media 域的 DDL 只有一份，住在 schema/proposals/ 里（迁移编号由 G00 在
# schema/registry/migrations.json 赋予），crate 侧用 include_str! 嵌进去：
# crates/features/media/src/db.rs:15。少了这一行，镜像构建会在编译 wxlike-media
# 时报 couldn't read .../schema/proposals/G04/0001_media.sql（#303 的 image 作业
# 就是这么红的——本地 cargo build 看不见，因为工作树里 schema/ 一直在）。
COPY schema schema
RUN cargo build --locked --release -p wxlike-server --features redis

# 运行阶段基础镜像与 containers/server/Dockerfile 逐段对齐：trixie-slim
# （2026-12-14 服务器 Trivy 取证；旧 bookworm-slim@99c0b25c 上 sqlite3
# CVE-2025-7458 与 zlib CVE-2023-45853 在 bookworm 内无法消除，trixie 下 CRITICAL=0）。
# 完整证据与例外台账见 docs/security/image-vuln-triage.md。
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

# 运行依赖定向升级与 release 镜像一致：只 --only-upgrade 抬这 5 个有 FixedVersion
# 的包（libc6/libc-bin、libzstd1、login.defs/passwd），其余台账包版本不动。
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates curl sqlite3 tini \
    && apt-get install -y --no-install-recommends --only-upgrade libc6 libc-bin libzstd1 login.defs passwd \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 wxlike \
    && useradd --uid 10001 --gid 10001 --no-create-home --shell /usr/sbin/nologin wxlike \
    && install -d -o 10001 -g 10001 -m 0750 /data /data/media
COPY --from=build /wxlike/target/release/wxlike-server /usr/local/bin/wxlike-server
ENV WXLIKE_DB=/data/wxlike.db \
    WXLIKE_MEDIA_DIR=/data/media \
    WXLIKE_HTTP=0.0.0.0:8099 \
    WXLIKE_QUIC=0.0.0.0:9443
VOLUME ["/data"]
USER 10001:10001
EXPOSE 8099 9443/udp
HEALTHCHECK --interval=10s --timeout=3s --start-period=20s --retries=6 \
    CMD ["curl", "-fsS", "http://127.0.0.1:8099/health"]
STOPSIGNAL SIGTERM
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/wxlike-server"]
