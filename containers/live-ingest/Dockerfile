# syntax=docker/dockerfile:1.7
# wxlike-live-ingest: the node that terminates a live source with FFmpeg and
# pushes MPEG-TS segments to wxlike-server.
#
# FFmpeg provenance is recorded in deploy/third-party/provenance.json and
# checked by ci/jobs/server/check_ffmpeg_notice.sh. The image keeps the exact
# version string under /opt/wxlike/ffmpeg-version.txt and the licence/source
# notice under /opt/wxlike/NOTICE so a running container can be audited.
#
# Build (repository root):
#   docker build -f containers/live-ingest/Dockerfile \
#     --build-arg GIT_REVISION=$(git rev-parse HEAD) -t wxlike-live-ingest:dev .

ARG RUST_IMAGE=rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97
FROM ${RUST_IMAGE} AS build

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY server ./server
COPY scripts ./scripts
# wxlike-platform（video 传递依赖）在编译期 include_str! 读取割接导入器 catalog 夹具快照。
COPY composition/data-import/inventory ./composition/data-import/inventory
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --locked --release -p wxlike-video --bin wxlike-live-ingest && \
    cp target/release/wxlike-live-ingest /usr/local/bin/wxlike-live-ingest

# 运行阶段基础镜像：trixie-slim（2026-12-14 服务器 Trivy 取证）。
# 旧 bookworm-slim@99c0b25c 上 sqlite3 CVE-2025-7458（affected，无 FixedVersion）
# 与 zlib CVE-2023-45853（will_not_fix）在 bookworm 内无法消除；trixie 下 CRITICAL=0。
# ffmpeg 版本在 trixie 下由构建期记录到 /opt/wxlike/ffmpeg-version.txt（provenance expected_version 为空）。
# 完整证据、兼容性评估与 HIGH 例外台账见 docs/security/image-vuln-triage.md。
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

ARG GIT_REVISION=unknown
ARG FFMPEG_EXPECTED_VERSION=""

LABEL org.opencontainers.image.title="wxlike-live-ingest" \
      org.opencontainers.image.description="Live source terminator (FFmpeg -> HLS segments)" \
      org.opencontainers.image.source="https://github.com/bear20252026/wxlike" \
      org.opencontainers.image.revision="${GIT_REVISION}" \
      org.opencontainers.image.licenses="AGPL-3.0-only AND LGPL-2.1-or-later"

# 运行依赖定向升级：trixie 上 CVE-2026-136270（libc6/libc-bin→deb13u6）与
# CVE-2026-124851（libzstd1→deb13u1）已有 FixedVersion，只用 --only-upgrade 抬这 5 个包，
# 其余台账包的版本不动（例外台账按 CVE+包+版本精确匹配，不能顺手 bump）。
# CVE-2026-150246（login.defs/passwd→deb13u1）已有 FixedVersion，定向升级。
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates ffmpeg tini \
    && apt-get install -y --no-install-recommends --only-upgrade libc6 libc-bin libzstd1 login.defs passwd \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 wxlike \
    && useradd --uid 10001 --gid 10001 --no-create-home --shell /usr/sbin/nologin wxlike \
    && install -d -o 10001 -g 10001 -m 0750 /work

COPY --from=build /usr/local/bin/wxlike-live-ingest /usr/local/bin/wxlike-live-ingest
COPY THIRD-PARTY-NOTICES.md /opt/wxlike/THIRD-PARTY-NOTICES.md

# Fail the build if the base image's FFmpeg is not the reviewed one. Empty
# means "record whatever Debian ships"; the release manifest records the exact
# version and image digest so the deployed artefact is still traceable.
RUN set -eux; \
    ffmpeg -version | head -n 1 > /opt/wxlike/ffmpeg-version.txt; \
    if [ -n "${FFMPEG_EXPECTED_VERSION}" ]; then \
      grep -F "${FFMPEG_EXPECTED_VERSION}" /opt/wxlike/ffmpeg-version.txt; \
    fi; \
    { \
      echo "FFmpeg: $(cat /opt/wxlike/ffmpeg-version.txt)"; \
      echo "Licence: LGPL-2.1-or-later (Debian builds without --enable-gpl)"; \
      echo "Source: https://ffmpeg.org/ and https://salsa.debian.org/multimedia-team/ffmpeg"; \
      echo "Full notices: /opt/wxlike/THIRD-PARTY-NOTICES.md"; \
    } > /opt/wxlike/NOTICE

USER 10001:10001
WORKDIR /work
STOPSIGNAL SIGTERM
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/wxlike-live-ingest"]
