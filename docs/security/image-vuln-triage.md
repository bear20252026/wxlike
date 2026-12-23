# 镜像漏洞分诊与处置报告（P3-S7 · `image` 作业 Trivy 真门禁首次拦截）

> **分支 / 基线**：`p3/s7-image-vuln`，base `build/prefill-server @ 8eaa52c`（即 C-11 真门禁那次提交）。
> **触发 CI**：run `49221407146`，head `8eaa52c`，`image` 作业红。
> **扫描器**：`aquasec/trivy:0.70.0`（与 CI `aquasecurity/trivy-action@v0.36.0` 内置 Trivy `v0.70.0` 一致）。
> **取证服务器**：`ubuntu@175.178.227.196`（docker 29.1.3；只写 `/opt/wxlike-build/image-vuln-p3s7/` 与 `/tmp`；未触碰 `wxlike-server-1` / `wxlike-redis-1`）。
> **取证时间**：2026-12-14 06:48–06:54 UTC（北京 14:48–14:54）。
> **纪律声明**：本分支**未**把 `exit-code` 改回 0、**未**把 `--fail-on` 改回 `none`、**未**删除/注释扫描步骤、**未**使用 `ignore-unfixed: true` 刷绿；只改 `containers/**` 与 `docs/**`，`docs/patches/**` 仅放 patch 文件；未改 `.github/**`、`ci/jobs/**`。
>
> **2026-12-22 #683 PR2 注**：本报告是 P3-S7 分支（base `8eaa52c`）的**历史取证记录**。
> 其中 `containers/admin/Dockerfile` 对应的独立 admin 镜像已在 #683 PR2 删除，admin 现嵌入
> `wxlike-server` 镜像（见 [`docs/adminx.md`](../adminx.md) §3.2）；报告里针对 admin 镜像的
> 扫描/升级条目仅作历史证据保留，不再对应现存构建物。server 与 live-ingest 镜像的 trixie
> 基础镜像结论与 `docs/security/image-vuln-exceptions.json` 例外台账仍有效。

---

## 0. 结论速览（TL;DR）

1. **CI 报错已在服务器逐字复现**：用旧钉版 `debian:bookworm-slim@sha256:99c0b25c…` 起容器、执行与 `containers/server/Dockerfile` 完全相同的 `apt-get install ca-certificates curl sqlite3 tini` 层并 `docker commit`，扫描结果为 **CRITICAL=3（unfixed 3）/ HIGH=101（unfixed 83）**，与 run `49221407146` 日志计数**逐字一致**（见 §3.2）。
2. **3 个 CRITICAL 在 bookworm 内无修复**：`CVE-2025-7458`（`libsqlite3-0`/`sqlite3` 3.40.1，`affected`，无 FixedVersion）与 `CVE-2023-45853`（`zlib1g` 1.2.13，`will_not_fix`）。升级到最新 bookworm tag（`e67eeead…`）**仍为 CRITICAL=3**，单纯升 bookworm digest 不能清零（见 §4）。
3. **处置（CRITICAL）**：运行阶段基础镜像切换到 **`debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0`**（Debian 13.8）。同款 apt 层复扫 **CRITICAL=0**（sqlite3 升至 3.46.1、zlib 升至 1.3.1）。已改 `containers/server/Dockerfile`、`containers/admin/Dockerfile`、`containers/live-ingest/Dockerfile` 三处运行阶段 `FROM`（见 §5.1）。
4. **残余 HIGH（trixie 56 条，其中 53 条上游无修复）**：当前门禁 `--fail-on critical-high` 按**总数**判定、且 trivy-action 步骤自身 `exit-code: "1"` 先失败，因此仅切 trixie 后 `image` 作业在 HIGH 维度**仍会红**。按任务允许的第二条路径，建立**带明确到期日（2027-01-14）的例外台账**（§7，机器可读版 `docs/security/image-vuln-exceptions.json`），并写清**门禁转绿的两层机制**（§8）。例外台账在门禁补丁落地前**不被** `summarize_image_scan.py` 读取，故 HIGH 转绿仍需主代理应用 `ci/jobs` 侧补丁（本分支无权改）。
5. **`if: always()` 补丁已产出**：`docs/patches/p3-s7-image-vuln-if-always/fix.patch`（给 `server-image-evidence` 的 upload-artifact 步骤补步骤级 `if: always()`），`git apply --check` 通过；**需要主代理应用**并重跑 `compose.py` 重生成 `.github/workflows/ci.yml`（见 §9）。

> **验收对照**：本任务同时满足「CRITICAL 归零的可复现扫描证据」（§5.1/§10）与「例外清单 + 明确期限 + 登记复查方式 + gate 转绿路径」（§7/§8）。CI 权威判定由主代理 push 后跑 CI 给出；本分支不 push、不开 PR、不合并。

---

## 1. 背景与复现口径

CI run `49221407146`（head `8eaa52c`）`image` 作业的关键原始日志（`/tmp/img.log`，2026-12-14T05:58:27Z）：

```text
INFO  Detected OS  family="debian" version="12.15"
INFO  [debian] Detecting vulnerabilities...  os_version="12" pkg_num=111
##[error]Process completed with exit code 1.            # trivy-action 步骤（exit-code: "1"）先失败
...
##[error]CRITICAL findings present (3) and --fail-on includes CRITICAL
##[error]HIGH findings present (101) and --fail-on includes HIGH
image scan: CRITICAL=3 (unfixed 3) HIGH=101 (unfixed 83)
##[error]Process completed with exit code 1.            # summarize 步骤（--fail-on critical-high）失败
```

- 扫描步骤定义：`ci/jobs/server/job.yml` C9 image vulnerability scan（trivy-action `v0.36.0`，`severity: CRITICAL,HIGH`、`ignore-unfixed: false`、`exit-code: "1"`）。
- summarize 步骤：`ci/jobs/server/job.yml` C9 summarize image scan（`if: always()`，`python ci/jobs/server/summarize_image_scan.py trivy-server-image.json --fail-on critical-high`）。
- 因 summarize 先失败、且 upload-artifact 步骤缺 `if: always()`，`server-image-evidence` artifact 未上传，CI 侧 JSON 拿不到。**因此必须在服务器自行复现扫描，不得等 artifact、不得把重跑当结论。**
- 运行阶段基础镜像（三处 Dockerfile，base `8eaa52c`）：`debian:bookworm-slim@sha256:99c0b25c46d0214d5a2091092e7908907dcaecd6a962cde0ac700acee222b6f3`（`containers/server/Dockerfile:36`、`containers/admin/Dockerfile:41`、`containers/live-ingest/Dockerfile:27`）。构建阶段 `rust:1.97.1-bookworm@sha256:0e2bca…` 不在最终镜像内，本次未扫未改。

### 1.1 门禁脚本判定逻辑（为什么 HIGH 也会拦）

`ci/jobs/server/summarize_image_scan.py` 的 `--fail-on critical-high`：

```python
blocking = {"none": (), "critical": ("CRITICAL",), "critical-high": ("CRITICAL", "HIGH")}[args.fail_on]
hit = [name for name in blocking if counts[name] > 0]   # 按“总数”，含已修复；无 allowlist
if hit:
    ...
    return 1
```

即：**CRITICAL 或 HIGH 总数 > 0 即 return 1**，脚本本身没有例外/忽略机制。此外 trivy-action 步骤的 `exit-code: "1"` 会在扫描步骤自身因发现漏洞而失败。因此转绿必须同时处理「trivy 扫描步骤」与「summarize 门禁」两层（见 §8），且不能靠改阈值/删步骤/ blanket `ignore-unfixed`。

---

## 2. 取证环境、扫描命令与元数据

### 2.1 环境

| 项 | 值 |
|---|---|
| 服务器 | `ubuntu@175.178.227.196`（sudo -n 免密；docker 须 `sudo docker`） |
| Docker | 29.1.3 |
| 扫描器镜像 | `aquasec/trivy:0.70.0`（`Version: 0.70.0`） |
| Trivy DB | schema `Version 2`；`UpdatedAt=2026-12-14T01:16:37.704744553Z`；`DownloadedAt=2026-12-14T06:48:14.588481114Z` |
| DB 源 | `ghcr.m.daocloud.io/aquasecurity/trivy-db:2`（默认 `mirror.gcr.io` 在该服务器连接超时；`ghcr.io` 仅 ~8KiB/s，均弃用；DB 解压缓存于 `trivy-cache/`） |
| 证据目录 | 服务器 `/opt/wxlike-build/image-vuln-p3s7/`（JSON/table/digest/脚本/`trivy-cache/`） |
| 扫描参数 | `--scanners vuln --severity CRITICAL,HIGH --skip-db-update`；JSON 用 `--format json --output`，table 用 `--format table`；挂载 `/var/run/docker.sock` 与 cache 卷 |

> 说明：CI runner 用 Trivy 官方 DB 源；本服务器因网络限制改用可达镜像源 `ghcr.m.daocloud.io`，DB 内容同为 `aquasecurity/trivy-db:2`（schema v2，更新时间 2026-12-14T01:16Z）。漏洞判定以该 DB 为准；主代理在 CI 复跑时会用官方源再次权威确认。

### 2.2 可复现扫描命令

首次下载 DB（默认源超时后改用可达源）：

```bash
sudo docker run --rm \
  -e TRIVY_DB_REPOSITORY=ghcr.m.daocloud.io/aquasecurity/trivy-db:2 \
  -v /opt/wxlike-build/image-vuln-p3s7/trivy-cache:/root/.cache/trivy \
  aquasec/trivy:0.70.0 image --download-db-only --quiet
```

扫描任意镜像（DB 已缓存，`--skip-db-update`，约 2s/次）：

```bash
sudo docker run --rm \
  -v /var/run/docker.sock:/var/run/docker.sock \
  -e TRIVY_DB_REPOSITORY=ghcr.m.daocloud.io/aquasecurity/trivy-db:2 \
  -v /opt/wxlike-build/image-vuln-p3s7/trivy-cache:/root/.cache/trivy \
  -v /opt/wxlike-build/image-vuln-p3s7:/work \
  aquasec/trivy:0.70.0 image \
    --scanners vuln --severity CRITICAL,HIGH --skip-db-update \
    --format json --output /work/<name>.json \
    <image-ref>
```

CI 构建镜像等价复现（在旧 digest 上执行与 `containers/server/Dockerfile` 相同的运行阶段 apt 层，再 commit）：

```bash
cid=$(sudo docker run -d debian:bookworm-slim@sha256:99c0b25c46d0214d5a2091092e7908907dcaecd6a962cde0ac700acee222b6f3 sleep 900)
sudo docker exec "$cid" sh -c '
  set -e
  apt-get update -qq
  apt-get install -y -qq --no-install-recommends ca-certificates curl sqlite3 tini
  rm -rf /var/lib/apt/lists/*'
sudo docker commit "$cid" wxlike-repro-old:scan
sudo docker rm -f "$cid"
# 然后用上面的扫描命令扫 wxlike-repro-old:scan
```

> 手动复现中 apt 源被改写为 `mirrors.tencentyun.com`（仅服务器网络适配，**未改动任何 Dockerfile 的 apt 源**）；安装包集合与版本来自 Debian stable，最终计数与 CI 逐字一致（pkg_num=111、CRITICAL=3/HIGH=101/unfixed 83），证明等价。

### 2.3 镜像 digest 与扫描时间

| 镜像 | digest | OS | 镜像 config 创建时间 | 扫描 CreatedAt(UTC) |
|---|---|---|---|---|
| 旧钉版 bookworm（CI 基线） | `sha256:99c0b25c46d0214d5a2091092e7908907dcaecd6a962cde0ac700acee222b6f3` | debian 12.15 | 2026-10-27 | 2026-12-14T06:48:19Z |
| 最新 bookworm tag | `sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e` | debian 12.15 | — | 2026-12-14T06:52:43Z |
| 最新 trixie tag（处置目标） | `sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0` | debian 13.8 | 2026-11-23 | 2026-12-14T06:53:18Z |

---

## 3. 扫描结果

### 3.1 裸基础镜像 `debian:bookworm-slim@99c0b25c…`（不含 Dockerfile apt 层）

裸镜像（debian 12.15，pkg_num=88）为 **CRITICAL=1（unfixed 1）/ HIGH=26（unfixed 8）**。完整 27 条如下（`FixedVersion=—` 表示 Trivy 未给出修复版本；状态 `will_not_fix`/`affected`/`fix_deferred` 均为上游暂无修复）：

| CVE | 包 | 当前版本 | FixedVersion | Trivy 状态 |
|---|---|---|---|---|
| `CVE-2023-45853` | `zlib1g` | `1:1.2.13.dfsg-1` | `—（无 FixedVersion）` | will_not_fix |
| `CVE-2025-6020` | `libpam-modules` | `1.5.2-6+deb12u2` | `1.5.2-6+deb12u3` | fixed |
| `CVE-2025-6020` | `libpam-modules-bin` | `1.5.2-6+deb12u2` | `1.5.2-6+deb12u3` | fixed |
| `CVE-2025-6020` | `libpam-runtime` | `1.5.2-6+deb12u2` | `1.5.2-6+deb12u3` | fixed |
| `CVE-2025-6020` | `libpam0g` | `1.5.2-6+deb12u2` | `1.5.2-6+deb12u3` | fixed |
| `CVE-2025-69720` | `libtinfo6` | `6.4-4` | `—（无 FixedVersion）` | affected |
| `CVE-2025-69720` | `ncurses-base` | `6.4-4` | `—（无 FixedVersion）` | affected |
| `CVE-2025-69720` | `ncurses-bin` | `6.4-4` | `—（无 FixedVersion）` | affected |
| `CVE-2026-109518` | `apt` | `2.6.1` | `2.6.2` | fixed |
| `CVE-2026-109518` | `libapt-pkg6.0` | `2.6.1` | `2.6.2` | fixed |
| `CVE-2026-124851` | `libzstd1` | `1.5.4+dfsg2-5` | `1.5.4+dfsg2-5+deb12u1` | fixed |
| `CVE-2026-136270` | `libc-bin` | `2.36-9+deb12u14` | `2.36-9+deb12u15` | fixed |
| `CVE-2026-136270` | `libc6` | `2.36-9+deb12u14` | `2.36-9+deb12u15` | fixed |
| `CVE-2026-16742` | `libsystemd0` | `252.39-1~deb12u2` | `—（无 FixedVersion）` | fix_deferred |
| `CVE-2026-16742` | `libudev1` | `252.39-1~deb12u2` | `—（无 FixedVersion）` | fix_deferred |
| `CVE-2026-41992` | `gzip` | `1.12-1` | `—（无 FixedVersion）` | fix_deferred |
| `CVE-2026-53613` | `bsdutils` | `1:2.38.1-5+deb12u3` | `2.38.1-5+deb12u4` | fixed |
| `CVE-2026-53613` | `libblkid1` | `2.38.1-5+deb12u3` | `2.38.1-5+deb12u4` | fixed |
| `CVE-2026-53613` | `libmount1` | `2.38.1-5+deb12u3` | `2.38.1-5+deb12u4` | fixed |
| `CVE-2026-53613` | `libsmartcols1` | `2.38.1-5+deb12u3` | `2.38.1-5+deb12u4` | fixed |
| `CVE-2026-53613` | `libuuid1` | `2.38.1-5+deb12u3` | `2.38.1-5+deb12u4` | fixed |
| `CVE-2026-53613` | `mount` | `2.38.1-5+deb12u3` | `2.38.1-5+deb12u4` | fixed |
| `CVE-2026-53613` | `util-linux` | `2.38.1-5+deb12u3` | `2.38.1-5+deb12u4` | fixed |
| `CVE-2026-53613` | `util-linux-extra` | `2.38.1-5+deb12u3` | `2.38.1-5+deb12u4` | fixed |
| `CVE-2026-54369` | `libacl1` | `2.3.1-3` | `—（无 FixedVersion）` | fix_deferred |
| `CVE-2026-85091` | `zlib1g` | `1:1.2.13.dfsg-1` | `1:1.2.13.dfsg-1+deb12u1` | fixed |
| `CVE-2026-9538` | `perl-base` | `5.36.0-7+deb12u4` | `—（无 FixedVersion）` | fix_deferred |

### 3.2 CI 构建镜像等价复现 `wxlike-repro-old:scan`（旧 digest + 同款 apt 层）

该镜像 pkg_num=111，**CRITICAL=3（unfixed 3）/ HIGH=101（unfixed 83）**，与 run `49221407146` 日志逐字一致。3 个 CRITICAL 全部 unfixed：

**CRITICAL（3 条，全部 unfixed）**

| CVE | 包 | 当前版本 | FixedVersion | Trivy 状态 |
|---|---|---|---|---|
| `CVE-2025-7458` | `libsqlite3-0` | `3.40.1-2+deb12u2` | `—（无 FixedVersion）` | affected |
| `CVE-2025-7458` | `sqlite3` | `3.40.1-2+deb12u2` | `—（无 FixedVersion）` | affected |
| `CVE-2023-45853` | `zlib1g` | `1:1.2.13.dfsg-1` | `—（无 FixedVersion）` | will_not_fix |

**HIGH 前 10 条（共 101 条，83 条 unfixed）**

| CVE | 包 | 当前版本 | FixedVersion | Trivy 状态 |
|---|---|---|---|---|
| `CVE-2026-109518` | `apt` | `2.6.1` | `2.6.2` | fixed |
| `CVE-2026-53613` | `bsdutils` | `1:2.38.1-5+deb12u3` | `2.38.1-5+deb12u4` | fixed |
| `CVE-2026-12064` | `curl` | `7.88.1-10+deb12u15` | `—（无 FixedVersion）` | fix_deferred |
| `CVE-2026-6276` | `curl` | `7.88.1-10+deb12u15` | `—（无 FixedVersion）` | affected |
| `CVE-2026-8286` | `curl` | `7.88.1-10+deb12u15` | `—（无 FixedVersion）` | fix_deferred |
| `CVE-2026-8458` | `curl` | `7.88.1-10+deb12u15` | `—（无 FixedVersion）` | fix_deferred |
| `CVE-2026-8927` | `curl` | `7.88.1-10+deb12u15` | `—（无 FixedVersion）` | fix_deferred |
| `CVE-2026-41992` | `gzip` | `1.12-1` | `—（无 FixedVersion）` | fix_deferred |
| `CVE-2026-54369` | `libacl1` | `2.3.1-3` | `—（无 FixedVersion）` | fix_deferred |
| `CVE-2026-109518` | `libapt-pkg6.0` | `2.6.1` | `2.6.2` | fixed |

> 其余 91 条 HIGH（共 101 条）的完整 JSON 见服务器 `/opt/wxlike-build/image-vuln-p3s7/repro-old.json`（sha256 `262d994e825decc0731ebfaa7b91c37c4b282901fb57a5159d9c93dfddd84eff`）与 `repro-old.table.txt`（sha256 `7838ad21237da10f11480da119b6487dd0b13626c2ca71d44e9cb1bde6ea2add`）。任务要求的 HIGH 前 10 条已在上表列出。

---

## 4. 候选处置对比（证据驱动，不拍脑袋）

| 扫描对象 | OS | CRITICAL | CRITICAL unfixed | HIGH | HIGH unfixed | 扫描 JSON sha256（服务器） |
|---|---|---:|---:|---:|---:|---|
| 旧 bookworm 裸镜像 `99c0b25c` | 12.15 | 1 | 1 | 26 | 8 | `9d6ebf67…86b43` |
| 旧 bookworm + apt 层 `repro-old`（=CI） | 12.15 | **3** | **3** | **101** | **83** | `262d994e…d84eff` |
| 最新 bookworm 裸镜像 `e67eeead` | 12.15 | 1 | 1 | 24 | 8 | `3c60a9ee…2691ffc` |
| 最新 bookworm + apt 层 `repro-bookworm` | 12.15 | **3** | **3** | 99 | 83 | （`repro-bookworm.json`） |
| 最新 trixie 裸镜像 `8aa5a7bf` | 13.8 | **0** | 0 | 53 | 46 | `8535312a…56b1ade` |
| 最新 trixie + apt 层 `repro-trixie`（处置目标） | 13.8 | **0** | 0 | 56 | 53 | `3f1abeee…49be4eb` |

**判读**：

- 升 bookworm 最新 digest **不能**清 CRITICAL：`CVE-2025-7458`（sqlite3）在 bookworm 稳定源仍 `affected` 无修复，`CVE-2023-45853`（zlib）`will_not_fix`；apt 层还会把 sqlite3/curl/krb5 等带入，使 CRITICAL 从 1 升到 3。
- 切 **trixie** 后 CRITICAL 归零：sqlite3 升至 `3.46.1-7+deb13u2`、zlib 升至 `1:1.3.dfsg+really1.3.1-1+deb13u1`，`CVE-2025-7458`/`CVE-2023-45853` 不再被报告。
- trixie 仍有 HIGH：裸镜像 53 条（46 unfixed），加 apt 层 56 条（53 unfixed）。这些多为 2026 年新 CVE，Debian trixie 13.8 稳定源在扫描时点为 `affected`/`fix_deferred`，无 FixedVersion（见 §7）。

---

## 5. 处置决策

### 5.1 CRITICAL：切换运行阶段基础镜像到 trixie（已落地，可复现 CRITICAL=0）

**决策依据**：3 个 CRITICAL 在 bookworm 内无 fixed 版本（最新 bookworm digest 复扫仍为 3）；trixie 同款 apt 层复扫 CRITICAL=0。故按任务路径「上游确实无修复 → 评估换基础镜像（debian:trixie-slim）」执行。

**改动文件**（仅运行阶段 `FROM`，构建阶段 `rust:1.97.1-bookworm` 不变）：

- `containers/server/Dockerfile`：运行阶段 `FROM debian:bookworm-slim@sha256:99c0b25c…` → `FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0`（附取证注释）。
- `containers/admin/Dockerfile`：同上。
- `containers/live-ingest/Dockerfile`：同上（附 ffmpeg 版本说明注释）。

**复扫结论（本地可自证部分）**：

```text
repro-trixie.json  OS=debian/13.8  CRIT=0(u0)  HIGH=56(u53)  CreatedAt=2026-12-14T06:53:54Z
```

`repro-trixie` 与改后 Dockerfile 运行阶段等价（同一 trixie digest + 同一 `apt-get install ca-certificates curl sqlite3 tini` 层）。**CI 权威复扫**（完整多阶段构建 + `verify-image.sh` + smoke）由主代理 push 后在 run 中确认；本分支不本地跑 CI。

> 根目录 `./Dockerfile:26` 也钉了旧 digest，但它不在本任务允许写范围（仅 `containers/**`、`docs/**`），**未改**，列为 §11 BLOCKED 由主代理/G00 同步。

### 5.2 HIGH 残留：期限化例外台账（不允许永久 allowlist）

trixie 下 53 条 unfixed HIGH 在上游稳定源无修复，且换 distroless 等镜像不能消除（运行时显式安装的 curl/sqlite3/tini/ca-certificates 及其传递依赖仍携带 glibc/libcurl/libsqlite3/ncurses/perl-base 等共享库；distroless 无包管理器，反而更难定点修复）。按任务第二条路径建立**逐条例外清单**（§7），每条含 CVE、包、当前版本、影响面、不可修原因、**明确复查日期 2027-01-14**、登记与复查方式。机器可读台账：`docs/security/image-vuln-exceptions.json`（13 个唯一 CVE / 53 个包行）。

### 5.3 门禁必须保持真拦（已遵守）

- 未改 `ci/jobs/server/job.yml` 的 `exit-code: "1"`、`severity: CRITICAL,HIGH`、`ignore-unfixed: false`；
- 未改 `summarize_image_scan.py` 的 `--fail-on critical-high`；
- 未删除/注释 C9 扫描步骤；
- 未使用 `ignore-unfixed: true`、未降阈值、未跳测试、未做永久 allowlist 刷绿。
- 例外台账是**审计登记 + 未来门禁补丁的数据源**，在门禁补丁落地前不会让 job 变绿（见 §8），不存在「假成功」。

---

## 6. trixie 兼容性评估（glibc / CA / tini / sqlite3 / ffmpeg）

| 维度 | 旧 bookworm（12.15） | 新 trixie（13.8） | 评估 |
|---|---|---|---|
| glibc | 2.36（构建阶段 `rust:1.97.1-bookworm`） | `libc6 2.41-12+deb13u5`，`libgcc-s1 14.2.0-19` | Rust gnu 目标二进制在旧 glibc 构建、在新 glibc 运行属**向前兼容**（glibc 保持旧符号）；`libgcc-s1` 已在 trixie-slim 中。最终以 CI smoke 为准。 |
| CA 证书 | `ca-certificates`（bookworm） | `ca-certificates 20250419+deb13u1`（repro-trixie 已装） | `/etc/ssl/certs` 正常生成，出站 TLS 不受影响。 |
| tini | `tini 0.19.0` | `tini 0.19.0-3+b8`（`/usr/bin/tini`） | 路径与 `ENTRYPOINT ["/usr/bin/tini","--",...]` 不变。 |
| sqlite3 | `3.40.1-2+deb12u2`（含 CRITICAL） | `sqlite3 3.46.1-7+deb13u2` + `libsqlite3-0` | CLI 与库均升级；服务端 sqlite 备份/巡检 CLI 用法不变；Rust 侧若用 rusqlite 捆绑库则不受系统版本影响。 |
| curl | `7.88.1` | `curl 8.14.1-2+deb13u7` | 健康检查 `curl -fsS` 用法不变。 |
| ffmpeg（live-ingest） | bookworm ffmpeg 5.x | trixie ffmpeg 7.x（`apt-get install ffmpeg` 由 live-ingest Dockerfile 安装） | `ci/jobs/server/check_ffmpeg_notice.sh` 仅校验 `ffmpeg version*` 版本行前缀、NOTICE 含 FFmpeg/LGPL|GPL/ffmpeg.org、`THIRD-PARTY-NOTICES.md` 非空、tini+ffmpeg 存在；`deploy/third-party/provenance.json` 的 ffmpeg `expected_version` 为空串（构建期记录），**无硬版本断言**，故 7.x 不被该脚本拦截。Dockerfile 构建期写 `/opt/wxlike/ffmpeg-version.txt`。**ffmpeg 大版本 5→7 的运行时行为需 CI smoke 终验**（见 §11）。 |
| 运行身份/根文件系统 | 非 root UID/GID 10001、`/data`、只读根 fs、HEALTHCHECK、STOPSIGNAL | 同左（均为发行版无关的 Dockerfile 指令） | 不变。 |

> 备注：`deploy/third-party/provenance.json:8` 与 `deploy/third-party/ffmpeg.md:15` 文案仍写 `debian:bookworm-slim`，`deploy/` 不在本任务写权限内，列为 §11 由主代理同步文案；不影响镜像构建与扫描。

---

## 7. HIGH 例外清单（逐条 · 明确期限 · 登记复查）

**适用范围**：`debian:trixie-slim@sha256:8aa5a7bf…` + 运行阶段 apt 层（`wxlike-repro-trixie:scan`，2026-12-14T06:53:54Z）中 **53 条 unfixed HIGH**，归并为 13 个唯一 CVE（同一 CVE 跨多个包）。每条均无 FixedVersion（`affected`/`fix_deferred`）。

| CVE | 受影响包（当前版本） | 状态 | 影响面（Trivy/NVD 标题摘要） | 为何当前不可修 | 复查期限 |
|---|---|---|---|---|---|
| `CVE-2025-69720` | `libtinfo6` `6.5+20250216-2`；`ncurses-base` `6.5+20250216-2`；`ncurses-bin` `6.5+20250216-2` | affected | ncurses/libtinfo6：缓冲区溢出可能导致任意代码执行（affected，暂无修复） | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-119373` | `libsqlite3-0` `3.46.1-7+deb13u2`；`sqlite3` `3.46.1-7+deb13u2` | affected | sqlite3/libsqlite3：SQL 解析/内存安全缺陷（trixie 3.46.1，暂无修复） | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-119374` | `libsqlite3-0` `3.46.1-7+deb13u2`；`sqlite3` `3.46.1-7+deb13u2` | affected | libsqlite3：SQLite 内存安全缺陷（暂无修复） | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-119379` | `libsqlite3-0` `3.46.1-7+deb13u2`；`sqlite3` `3.46.1-7+deb13u2` | affected | sqlite3/libsqlite3：SQLite 内存安全缺陷（暂无修复） | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-12064` | `curl` `8.14.1-2+deb13u7`；`libcurl4t64` `8.14.1-2+deb13u7` | affected | curl/libcurl：HTTP/2 或协议处理相关内存问题（Debian 标记 fix_deferred） | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-16742` | `libsystemd0` `257.13-1~deb13u1`；`libudev1` `257.13-1~deb13u1` | affected | systemd/libsystemd0/libudev1：systemd-homed 缺少 home-record 签名校验的本地提权（fix_deferred） | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-54369` | `libacl1` `2.3.2-2+b1` | affected | libacl：符号链接穿越导致的权限提升（libacl 函数） | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-76642` | `bsdutils` `1:2.41.5-0+deb13u1`；`libblkid1` `2.41.5-0+deb13u1`；`liblastlog2-2` `2.41.5-0+deb13u1`；`libmount1` `2.41.5-0+deb13u1`；`libsmartcols1` `2.41.5-0+deb13u1`；`libuuid1` `2.41.5-0+deb13u1`；`login` `1:4.16.0-2+really2.41.5-0+deb13u1`；`mount` `2.41.5-0+deb13u1`；`util-linux` `2.41.5-0+deb13u1` | affected | util-linux 系列：mount/umount 等工具在受限挂载下的源固定问题（本地提权/挂载绕过面） | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-78408` | `bsdutils` `1:2.41.5-0+deb13u1`；`libblkid1` `2.41.5-0+deb13u1`；`liblastlog2-2` `2.41.5-0+deb13u1`；`libmount1` `2.41.5-0+deb13u1`；`libsmartcols1` `2.41.5-0+deb13u1`；`libuuid1` `2.41.5-0+deb13u1`；`login` `1:4.16.0-2+really2.41.5-0+deb13u1`；`mount` `2.41.5-0+deb13u1`；`util-linux` `2.41.5-0+deb13u1` | affected | util-linux 系列：bind mount 源未固定导致的 X-mount.* 选项问题 | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-78409` | `bsdutils` `1:2.41.5-0+deb13u1`；`libblkid1` `2.41.5-0+deb13u1`；`liblastlog2-2` `2.41.5-0+deb13u1`；`libmount1` `2.41.5-0+deb13u1`；`libsmartcols1` `2.41.5-0+deb13u1`；`libuuid1` `2.41.5-0+deb13u1`；`login` `1:4.16.0-2+really2.41.5-0+deb13u1`；`mount` `2.41.5-0+deb13u1`；`util-linux` `2.41.5-0+deb13u1` | affected | util-linux 系列：受限 bind mount 未固定源的同类问题 | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-78410` | `bsdutils` `1:2.41.5-0+deb13u1`；`libblkid1` `2.41.5-0+deb13u1`；`liblastlog2-2` `2.41.5-0+deb13u1`；`libmount1` `2.41.5-0+deb13u1`；`libsmartcols1` `2.41.5-0+deb13u1`；`libuuid1` `2.41.5-0+deb13u1`；`login` `1:4.16.0-2+really2.41.5-0+deb13u1`；`mount` `2.41.5-0+deb13u1`；`util-linux` `2.41.5-0+deb13u1` | affected | util-linux 系列：restricted bind mounts 未 pin source，允许 X-mount.owner/group/mode 篡改 | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-8458` | `curl` `8.14.1-2+deb13u7`；`libcurl4t64` `8.14.1-2+deb13u7` | affected | curl/libcurl：协议处理缺陷（Debian 标记 affected，暂无修复版本） | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |
| `CVE-2026-9538` | `perl-base` `5.40.1-6+deb13u1` | fix_deferred | perl-base：Archive-Tar 构造超大 entry 头导致拒绝服务（fix_deferred） | 上游 Debian trixie 13.8 暂无 FixedVersion（affected/fix_deferred）；换 distroless 等基础镜像仍携带 glibc/util-linux/curl/ncurses/perl/sqlite 等运行库，不能消除 | **2027-01-14**（到期未续扫/未续期则门禁失败关闭） |

### 7.1 登记方式

- **人工审计台账（本文件）**：§7 表格即权威人工登记，含 CVE、包+当前版本、状态、影响面、不可修原因、复查期限。
- **机器可读台账**：`docs/security/image-vuln-exceptions.json`（schema `wxlike-image-vuln-exceptions/v1`，13 条 / 53 包行，含 `expires_at`、`owner`、`version_fingerprint`、`gate_enforcement`）。
- **登记变更走 PR + 安全评审**：新增例外必须附 Trivy JSON 证据（CVE/包/版本/FixedVersion=None/扫描时间/DB 版本）与影响面；禁止无证据登记。

### 7.2 复查机制（到期失败关闭，禁止永久 allowlist）

1. **周期复扫**：每次 `image` job 用最新 Trivy DB 重扫；出现新 CVE 或某条出现 FixedVersion 时，必须在同一 PR 内升级基础镜像/apt 或更新台账。
2. **明确到期日**：本批所有条目 `expires_at = 2027-01-14`（自 2026-12-14 起 31 天）。**到期前 7 天（2027-01-07）** 由 owner `G16`（`ci/jobs/policy/known-gaps.json` 的 `OPS-IMAGE-SCAN-GATE`）复扫。
3. **续期条件**：仍无修复时，重新登记**新的** `expires_at`（不得自动续期、不得永久 allowlist），并在本文件追加续期记录（新扫描时间、Trivy DB 版本、镜像 digest、JSON sha256、仍无修复的证据）。
4. **到期未续 = 失败关闭**：门禁补丁（§8）对过期条目拒绝放行（ignore-policy 不放行 / summarize 不扣除），`image` job 变红，禁止合并。
5. **版本指纹失效**：例外仅对登记的 `CVE + 包名 + installed_version` 组合生效；包版本升级后指纹不匹配，条目自动失效，需重新评估。
6. **影响面复核**：容器以非 root（10001）运行、不挂载宿主块设备、不运行 systemd-homed/perl 业务进程，部分 CVE 实际攻击面受限（见上表影响面列）；但**攻击面受限不等于免修**，到期仍须复扫并优先升级。

---

## 8. gate 转绿路径（保持真拦，不降级）

当前有**两层**都会让 `image` job 红，必须分别处理：

1. **trivy-action 扫描步骤**：`exit-code: "1"` + `ignore-unfixed: false`，发现漏洞即步骤失败。
2. **summarize 门禁步骤**：`--fail-on critical-high` 按 CRITICAL/HIGH **总数** >0 返回 1（`summarize_image_scan.py:75-80`），无 allowlist。

### 8.1 第一层：CRITICAL 转绿（本分支已完成）

切 trixie 后 `repro-trixie` **CRITICAL=0**（§5.1）。主代理 push 后 CI 权威复扫确认 CRITICAL 维度归零。

### 8.2 第二层：残余 HIGH 转绿（需主代理应用 `ci/jobs` 补丁，本分支无权改）

在**不改动** `exit-code: "1"`、`--fail-on critical-high`、不删扫描步骤、不使用 blanket `ignore-unfixed` 的前提下，推荐**过期强制的 Trivy ignore-policy**作为单一收口：

- 新增 `ci/jobs/server/trivy-image-ignore.rego`（或等价 `.trivyignore` + 过期包装），仅放行 `docs/security/image-vuln-exceptions.json` 中**未过期且版本指纹匹配**的 13 个 CVE；**过期/未登记/版本不匹配一律不放行（fail-closed）**。
- 在 `ci/jobs/server/job.yml` 的 C9 扫描步骤给 `aquasecurity/trivy-action@v0.36.0` 增加 `ignore-policy` 输入指向该文件（Trivy v0.70.0 Rego 契约以官方文档为准，落地前在服务器用 `trivy image --ignore-policy` 本地验证过期与未登记两种情形均失败）。
- 被放行的 CVE 不进入 Trivy JSON，因此 trivy-action 步骤与 summarize 步骤看到的都是「未被接受的发现」；若存在未登记/过期 HIGH，两层仍红。
- 应用后重跑 `python3 ci/jobs/compose.py --output-dir ci/jobs/generated`、`python3 ci/jobs/compose.py --check`，由 G00 同步 `.github/workflows/ci.yml` 后 `python3 ci/jobs/compose.py --check-live`。

> 备选（不推荐单独使用）：扩展 `summarize_image_scan.py` 读取台账并仅扣除「未过期 + 版本匹配」的例外计数；但 trivy-action 步骤的 `exit-code: "1"` 仍会先失败，故仍需 ignore-policy 或等价手段，不能只改 summarize。

**明确禁止的「刷绿」做法**：把 `exit-code` 改回 0、把 `--fail-on` 改回 `none`、删除/注释 C9 扫描步骤、`ignore-unfixed: true` 一刀切忽略所有 unfixed、无期限永久 allowlist、跳过测试。这些均违反任务硬纪律，本分支未做，也不建议主代理做。

### 8.3 转绿后的保持

- 台账到期（2027-01-14）前必须复扫续期或升级；门禁补丁应把 `expires_at` 作为硬约束（过期即红）。
- `ci/jobs/policy/known-gaps.json` 的 `OPS-IMAGE-SCAN-GATE`（owner G16，open，close_when=修或接受全部 CRITICAL/HIGH 并保持 image job 绿）在 HIGH 例外机制落地且 CI 转绿后，由主代理按其流程关闭。

---

## 9. `if: always()` 证据上传补丁（需要主代理应用）

**补丁文件**：`docs/patches/p3-s7-image-vuln-if-always/fix.patch`（471 字节，纯 fragment unified diff，`git apply --check -p1` 已通过）。

**改动**：给 `ci/jobs/server/job.yml` 中 `server-image-evidence` 的 `actions/upload-artifact@v7` 步骤补步骤级 `if: always()`（与上方 summarize 步骤第 69 行既有 `if: always()` 同风格），确保扫描/summarize 失败时仍上传 `trivy-server-image.json`、SPDX 与 `.smoke-evidence/`。

```diff
@@ -69,6 +69,7 @@
         if: always()
         run: python ci/jobs/server/summarize_image_scan.py trivy-server-image.json --fail-on critical-high
       - uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # actions/upload-artifact@v7
+        if: always()
         with:
           name: server-image-evidence
```

**需要主代理执行（本分支不得改 `ci/jobs/**` 与 `.github/**`）**：

```bash
# 1) 在具备 ci/jobs 写权限的分支应用 fragment 补丁
git apply docs/patches/p3-s7-image-vuln-if-always/fix.patch
# 2) 重生成 generated 工作流
python3 ci/jobs/compose.py --output-dir ci/jobs/generated
python3 ci/jobs/compose.py --check
# 3) 由 G00 把 generated 同步到 .github/workflows/ci.yml（含 run 49221407146 中缺失的 upload if: always()）
python3 ci/jobs/compose.py --check-live
```

> 说明：fragment 里 summarize 步骤本就有 `if: always()`，缺失的是 upload-artifact 步骤；本补丁只补这一处。`docs/patches/**` 按纪律只放 patch 文件，未在该目录放 README。

---

## 10. 复扫结论与回滚

### 10.1 复扫结论（服务器实测，可复跑）

```text
repro-old   (bookworm 旧 digest + apt 层) : CRITICAL=3(u3) HIGH=101(u83)  ← 与 CI run 49221407146 一致
repro-bookworm (最新 bookworm + apt 层)   : CRITICAL=3(u3) HIGH=99(u83)   ← 升 bookworm 无效
repro-trixie (trixie + apt 层, 处置目标)   : CRITICAL=0(u0) HIGH=56(u53)   ← CRITICAL 归零
trixie-latest (trixie 裸镜像)             : CRITICAL=0(u0) HIGH=53(u46)
```

关键原始行（repro-trixie JSON 计数，CreatedAt `2026-12-14T06:53:54.522799137Z`）：`CRITICAL=0`；3 个原 CRITICAL CVE 在 trixie 报告中均不再出现（sqlite3 3.46.1、zlib 1.3.1）。

### 10.2 回滚命令

```bash
# 回滚本分支提交（保留提交历史时）
git revert <commit-sha>
# 或直接把工作树重置到基线（丢弃本分支提交）
git reset --hard 8eaa52c
# 仅回滚 if-always 补丁（在主代理应用后）
git apply -R docs/patches/p3-s7-image-vuln-if-always/fix.patch
# Dockerfile 基线回退（如 CI smoke 不接受 trixie）：
#   将三处运行阶段 FROM 改回 debian:bookworm-slim@sha256:99c0b25c46d0214d5a2091092e7908907dcaecd6a962cde0ac700acee222b6f3
```

---

## 11. 仍 BLOCKED / 需主代理与 CI 权威确认项

1. **CI 权威判定**：本子代理不 push、不跑 CI；trixie 切换后的完整多阶段构建、`verify-image.sh`、`smoke.sh`、`check_ffmpeg_notice.sh` 由主代理 push 后在 run 中确认。本地已自证：扫描 CRITICAL=0、运行时依赖（libc6/libgcc-s1/ca-certificates/tini/sqlite3/curl）在 trixie 镜像中存在。
2. **HIGH 门禁转绿补丁**：`ci/jobs/server/trivy-image-ignore.rego`（或等价）+ C9 步骤 `ignore-policy` 接线 + `compose.py` 重生成，属 `ci/jobs/**`/`.github/**`，本分支无权改；在其落地前 `image` job 在 HIGH 维度仍红（台账已备齐，可直接作为策略数据源）。
3. **`if: always()` 补丁应用**：见 §9，**需要主代理应用**并重跑 compose 链。
4. **根 `./Dockerfile:26`** 仍钉旧 bookworm digest（不在 `containers/**`、`docs/**` 写范围），需主代理/G00 决定是否同步切 trixie。
5. **`ci/jobs/policy/action-pins.json:35`** 的 `images.debian = "debian:bookworm-slim"` 为策略元数据（无脚本据此校验 Dockerfile FROM，已核实 `check_pins.py`/`compose.py`/`test_ci.py` 均不读 `images` 段），建议主代理在门禁补丁中一并更新为 trixie 以保持一致；本分支不改 `ci/jobs/**`。
6. **`deploy/third-party/provenance.json:8` 与 `deploy/third-party/ffmpeg.md:15`** 文案仍写 bookworm；`deploy/` 不在写范围，需主代理同步（ffmpeg 5→7 行为以 CI smoke 为准）。
7. **例外到期复查**：2027-01-07 前由 G16 复扫，2027-01-14 到期失败关闭；续期必须留痕，禁止永久 allowlist。

---

## 12. 证据清单（可审计）

**服务器（可复跑，只写 `/opt/wxlike-build/image-vuln-p3s7/`）**：

| 文件 | sha256 |
|---|---|
| `base-bookworm-99c0b25c.json` | `9d6ebf677254019566276d869ddd5dde80d2d31a012ede7d095e1c6360a86b43` |
| `base-bookworm-99c0b25c.table.txt` | `13f4c0f844ad021dea4dd5d4d3a78d3353720ee02e0ef630a2d147f36a35415b` |
| `repro-old.json`（=CI 计数） | `262d994e825decc0731ebfaa7b91c37c4b282901fb57a5159d9c93dfddd84eff` |
| `repro-old.table.txt` | `7838ad21237da10f11480da119b6487dd0b13626c2ca71d44e9cb1bde6ea2add` |
| `repro-trixie.json`（CRITICAL=0） | `3f1abeee31ef73040bec2306344993c6dc413a5421af89beba87b5f6049be4eb` |
| `repro-trixie.table.txt` | `f70dd87e1d67939594b8817c1f2d7137231a2996d759f5606600fdf0156beb41` |
| `bookworm-latest.json` | `3c60a9eec45260b789b51bbeb7a8aa31423fa04e9c42ff744826070532691ffc` |
| `trixie-latest.json` | `8535312a8eeed5a5c0c687c4dcb8c68c4d32ea3425fa8aaf468060e0b56b1ade` |

另有 `repro-bookworm.json`、`*.digest`、`scan_base2.sh`、`scan_compare.sh`、`trivy-cache/`（Trivy DB 缓存）与首次默认源失败日志 `*-default-mirror-failed.log`。

**仓库内交付物**：

- `docs/security/image-vuln-triage.md`（本文件）。
- `docs/security/image-vuln-exceptions.json`（机器可读例外台账，13 CVE / 53 包行，`expires_at=2027-01-14`）。
- `docs/patches/p3-s7-image-vuln-if-always/fix.patch`（`if: always()` 补丁，**需要主代理应用**）。
- `containers/server/Dockerfile`、`containers/admin/Dockerfile`、`containers/live-ingest/Dockerfile`（运行阶段切 trixie digest）。

**新增自动化测试**：无。本任务为取证扫描、文档台账、Dockerfile 基线与补丁；回归证据为服务器 Trivy 复扫命令与上述原始计数/关键行（§10.1），未新增 Rust/单元测试（硬纪律要求生产代码 unwrap/expect 保持 0，本任务未改生产代码）。

## 13. PR #494 配套：Trivy ignore 机制服务器实跑复核（2026-12-14 晚）

> 背景：集成基线在 CI 生成链落地「台账 → `.trivyignore.yaml`」过期强制机制
> （`ci/jobs/server/image_scan_exceptions.py` + C9 `trivyignores`）。本节为服务器
> `175.178.227.196` 上 `aquasec/trivy:0.70.0` 对 `wxlike-repro-trixie:scan`
> （trixie `8aa5a7bf` + 与 `containers/server/Dockerfile` 相同 apt 层）的实跑结论。

### 13.1 机制有效性（已实证，非推演）
- `.trivyignore.yaml` 的 `purls:` 字段按 **包名 + 版本精确匹配**：把某条 purl 版本改成
  `9.9.9` 或包名改成不存在值，对应 finding 立即回升（11→14）。
- `expired_at` 由 Trivy 原生解析：把条目改为 `2020-01-01` 后该条不再豁免、finding 回升，
  与生成器自身的到期 `::error::` 退出形成双重失败关闭。
- CLI 标志为 `--ignorefile`（不存在 `--trivyignore`）；CI 侧由 trivy-action 的
  `trivyignores` 输入映射到该标志。

### 13.2 缺陷：Debian epoch 导致 8 条 purl 失配（生成器已修）
生成器原用 `InstalledVersion` 原样拼 `pkg:deb/debian/<pkg>@<version>`，对带 epoch 的包
（`bsdutils`、`login`，版本段含 `1:`）与 Trivy 归一化 PURL（epoch 进入 `?epoch=1` 查询参数）
不一致，导致 CVE-2026-76642/78408/78409/78410 在这两个包上共 8 行未被豁免。
**修复**：`purl()` 拼版本前剥掉 `^\\d+:` 前缀（实测剥除后残留 11→3），并补 4 条单测
（epoch 剥离 / 过期失败关闭 / 有修复版本拒绝豁免 / 台账缺失不放行）。

### 13.3 残余 3 条 fixed HIGH 改为升级镜像（不能豁免）
ignore 之后剩余 3 条均为**已有 FixedVersion** 的 fixed 状态，台账按设计不收：
`CVE-2026-136270` libc-bin/libc6 `2.41-12+deb13u5 → 2.41-12+deb13u6`、
`CVE-2026-124851` libzstd1 `1.5.7+dfsg-1 → 1.5.7+dfsg-1+deb13u1`。
处理：三处 Dockerfile 运行阶段在安装段之后追加
`apt-get install -y --no-install-recommends --only-upgrade libc6 libc-bin libzstd1`，
只抬这 3 个包，其余台账包版本不动（台账按 CVE+包+版本精确匹配，全量 `upgrade` 会让其余条目失配）。

### 13.4 端到端转绿证据（服务器复现）
构建 `wxlike-repro-trixie-upgraded:scan`（定向升级上述 3 包）：
- 裸扫 **HIGH=53**（3 条 fixed 消失，53 条 unfixed 版本未变）；
- 叠加 epoch 修正版 ignore：`remaining={} total=0` → **CRITICAL=0 / HIGH=0**。

### 13.5 证据 sha256（服务器 `/opt/wxlike-build/image-vuln-p3s7/`）
`ignore-exact.json` `dd421e9a…cbe8`（11 条）、`ignore-epochfix.json` `48a82336…125`（3 条）、
`upgraded-baseline.json` `060967ed…551`（53 条）、`upgraded-ignored.json` `28fb6595…02c48`（0 条）、
`ti-expired.json` `0679469a…f923`、`ti-badpurl.json` `364e4bb3…4707`、`ti-badname.json` `8ce8d000…253b`。

## 14. 2026-12-15 Trivy DB 更新后新增 HIGH 登记：CVE-2026-91094（dpkg 1.22.22，无修复）

### 14.1 发现与定性
- 2026-12-15 晚 CI 的 `image` 作业在 `PR #520/#521/#522/#523` 上统一失败：`HIGH findings present (1) and --fail-on includes HIGH`，`image scan: CRITICAL=0 (unfixed 0) HIGH=1 (unfixed 1)`。
- 该次扫描在 2026-12-15T22:38:06Z 全新下载 Trivy DB（147.99MiB，`mirror.gcr.io/aquasec/trivy-db:2`），同一镜像内容当日 19:37 的 run 为 `HIGH=0`，20:02 起为 `HIGH=1`；已合并的 #519 当时 `image`/`gate` 均为 PASS。四个 PR 均未改 `containers/`、`.github/`、`Cargo.toml`、`Cargo.lock`。定性为 **Trivy 漏洞库更新后的基线漂移**，非任何 PR 引入。

### 14.2 原始字段（取自 artifact `server-image-evidence`，非转述）
- 来源：CI run `49662981069` / job `152966461129`（PR #523 head `15615eef`），扫描时刻 `2026-12-15T22:38:12Z`，`aquasec/trivy 0.70.0`，报告 `trivy-server-image.json` sha256 `3b3f92009467a23c2f4f47d12e6362a98811291b2ebd999f9f9896ef831682f1`。
- 镜像：`wxlike-server:ci`（debian 13.8，ImageID `sha256:8c336b99…3f71`，基础镜像 `debian:trixie-slim@sha256:8aa5a7bf…44a0`）。
- 唯一 HIGH：`CVE-2026-91094`，包 `dpkg`，`InstalledVersion 1.22.22`，`Status: affected`，**报告无 `FixedVersion` 字段（null）**，PURL `pkg:deb/debian/dpkg@1.22.22?arch=amd64&distro=debian-13.8`，CWE-22，CVSS 3.1 7.1。
- Trivy DB `updated_at`：作业日志只打印了 `Need to update DB` 与下载量 147.99MiB，未打印 DB updated_at，故照实记录"当次全量重新下载"与扫描时刻。
- 该次报告共 1 条漏洞：其余 13 CVE / 53 包行已被现有台账生成的 `.trivyignore.yaml` 命中豁免。

### 14.3 登记（按用户授权，走仓库既有有界例外机制）
- 条目追加在 `docs/security/image-vuln-exceptions.json` 末尾：`cve=CVE-2026-91094`、`severity=HIGH`、`packages=[{name: dpkg, installed_version: 1.22.22}]`、`trivy_status=affected`、`fixed_version=null`、`registered_at=2026-12-16`、`expires_at=2027-01-14`、`owner=G16（OPS-IMAGE-SCAN-GATE）`。
- `counts` 同步：`exception_cves 13→14`、`exception_package_rows 53→54`、`high_unfixed 53→54`、`high_total 56→54`（原 56 = 53 unfixed + 3 fixed，那 3 条 fixed 已由 Dockerfile `--only-upgrade` 抬掉；本次新增 1 条 unfixed → 54）。
- `impact`：dpkg 解包 3.0 (quilt) 源码包目录穿越（CWE-22），可修改/删除符号链接指向的任意文件；运行期不执行 apt/dpkg 安装、非 root 10001:10001、根文件系统只读（`verify-image.sh`/`smoke.sh` 以 `--read-only` 验证），利用面仅限镜像构建阶段与已能执行命令后的本地提权。
- `why_unfixable`：Debian trixie 13.8 稳定源扫描时点无 FixedVersion（Status=affected）；Dockerfile 已对可升级包做 `--only-upgrade`，`dpkg 1.22.22` 无可用升级版本。
- 到期复核：2027-01-07（到期前 7 天）由 owner 用最新 Trivy DB 复扫；出现 FixedVersion 则升基础镜像并删除该条目，否则按 `review_policy` 续期并在此追加记录。到期未续：生成器退出 1 + Trivy 不再豁免，双重失败关闭。

## 15. 2026-12-16 Trivy DB 再刷新后新增 HIGH 登记：CVE-2026-119586（sqlite3 / libsqlite3-0 3.46.1-7+deb13u2，无修复）

### 15.1 发现与定性
- 2026-12-16 早，PR #522（rebase 到含 #523/#520/#521 的 main `e3cef517`，head `3acf67dd`）的 `image` 作业再次失败：`HIGH findings present (2) and --fail-on includes HIGH`，`image scan: CRITICAL=0 (unfixed 0) HIGH=2 (unfixed 2)`（run 49705028295 / job 153111491376）。
- 该次扫描在 2026-12-16T03:05:48Z 再次 `Need to update DB` 全量下载 Trivy DB；此前同一天 #523/#520/#521 的 `image` 均 SUCCESS（当时 DB 尚无此条）。
- 上一轮登记的 `CVE-2026-91094`（dpkg）已被台账生成的 `.trivyignore.yaml` 豁免（本次扫描 JSON 中不存在）。#522 未改 Dockerfile/依赖清单。定性为 **Trivy DB 再次更新后的基线漂移**，非 #522 代码引入。

### 15.2 原始字段（取自 artifact `server-image-evidence`，非转述）
- 来源：CI run `49705028295` / job `153111491376`，扫描时刻 `2026-12-16T03:05:57Z`，`aquasec/trivy 0.70.0`，报告 `trivy-server-image.json` sha256 `0d0d563a0de340980c417a4a901b19c0d04ed99c0fb6f5b2bf0aacc01c3d677d`。
- 镜像 `wxlike-server:ci`（debian 13.8，ImageID `sha256:4ba6e33c…75f4`，基础镜像 `debian:trixie-slim@sha256:8aa5a7bf…44a0`）。
- 2 条 HIGH 同属 `CVE-2026-119586`：`libsqlite3-0` `3.46.1-7+deb13u2` 与 `sqlite3` `3.46.1-7+deb13u2`；`Status: affected`，**`FixedVersion` 为 null**；Title `sqlite: Arbitrary command execution via .recover command`；CWE-77；CVSS 3.1 7.8（AV:L/PR:N/UI:R）、CVSS 4.0 8.5。
- 该次报告共 2 条漏洞（即上述两条）；OS 包 107 个，语言依赖文件 0 个。

### 15.3 登记（与 §14 同一授权口径、同一有界例外机制）
- 条目追加在 `docs/security/image-vuln-exceptions.json` 末尾：`cve=CVE-2026-119586`、`severity=HIGH`、`packages=[libsqlite3-0 3.46.1-7+deb13u2, sqlite3 3.46.1-7+deb13u2]`、`trivy_status=affected`、`fixed_version=null`、`registered_at=2026-12-16`、`expires_at=2027-01-14`、`owner=G16（OPS-IMAGE-SCAN-GATE）`。
- `counts` 同步：`exception_cves 14→15`、`exception_package_rows 54→56`、`high_unfixed 54→56`、`high_total 54→56`。
- `impact`：sqlite3 CLI `.recover` 命令注入（CWE-77），`.recover` 输出可携带攻击者植入的 `.shell`/`.system` 行；运行期不运行 sqlite3 CLI 的 `.recover`、非 root 10001:10001、根文件系统只读，利用需已能写库并诱导把 `.recover` 输出管道给 sqlite3。
- `why_unfixable`：Debian trixie 13.8 稳定源扫描时点无 FixedVersion（Status=affected）；`sqlite3 3.46.1-7+deb13u2` 为 trixie 源中可用最新版本，Dockerfile `--only-upgrade` 仅覆盖 libc6/libc-bin/libzstd1，无修复版本可升。
- 到期复核同 §14 的 `review_policy`（2027-01-07 复扫；到期未续：生成器退出 1 + Trivy 不再豁免）。

## 16. 2026-12-16 fixed HIGH 定向升级：CVE-2026-150246（login.defs / passwd 1:4.17.4-2 → 1:4.17.5-0+deb13u1）

### 16.1 发现与定性
- 2026-12-16 上午，PR #533/#534 的 `image` 作业在 `wxlike-server:ci`（debian 13.8，基础镜像 `debian:trixie-slim@sha256:8aa5a7bf…44a0`）上 Trivy 报 `CRITICAL=0 HIGH=2`，两条同属 `CVE-2026-150246`（shadow-utils LPE：AccountsService 与 shadow-utils 前缀符号链接竞争提权），分别落在 `login.defs` 与 `passwd` 包。
- 两条均为 `Status: fixed`、`FixedVersion=1:4.17.5-0+deb13u1`（InstalledVersion `1:4.17.4-2`）。按 `ci/jobs/server/image_scan_exceptions.py` 的设计，带 `fixed_version` 的条目不得登记豁免（"patch the image instead of waiving it"），故走镜像定向升级正路，**不改动** `docs/security/image-vuln-exceptions.json`。

### 16.2 原始字段（取自证据 JSON，非转述）
- 证据报告 `/tmp/evd534/trivy-server-image.json`，sha256 `cf2e80f0f688b3067438faee11f83ef9dbb14fd7f6d0b9a7f1be711477bdd1b9`，`CreatedAt=2026-12-16T08:51:57.569476367Z`，`aquasec/trivy 0.70.0`，`ArtifactName=wxlike-server:ci`，ImageID `sha256:4b86209e…56c4`。
- 报告共 2 条漏洞（即上述两条）：`login.defs` `1:4.17.4-2`、`passwd` `1:4.17.4-2`，`FixedVersion` 均为 `1:4.17.5-0+deb13u1`，`Severity=HIGH`，`Status=fixed`。

### 16.3 处置（三处 Dockerfile 保持一致）
- 在 `containers/server/Dockerfile`、`containers/admin/Dockerfile`、`containers/live-ingest/Dockerfile` 运行阶段的 `--only-upgrade` 列表追加 `login.defs passwd`，与既有 `libc6 libc-bin libzstd1` 一并定向升级（三者基础镜像同为 `debian:trixie-slim@sha256:8aa5a7bf…44a0`），并在注释补记 CVE-2026-150246（login.defs/passwd→deb13u1）已有 FixedVersion。
- 只抬这 5 个包，其余台账包版本不动（例外台账按 CVE+包+版本精确匹配，全量 `upgrade` 会让其余条目失配）；不新增豁免、不放宽 `--fail-on` 阈值、不改 `.github/workflows/**` 与 `ci/jobs/**`。
- 升级后由 CI `image` 作业重建镜像并重扫权威确认 `CRITICAL/HIGH` 计数；若仍有新 HIGH 或 login.defs/passwd 未升到 `1:4.17.5-0+deb13u1`，按 Trivy 表格行（PkgName/Installed/Fixed）上报，不自行改台账或放宽阈值。

## 17. 2026-12-19 Trivy DB 刷新后新增 HIGH 登记：CVE-2026-154739 / CVE-2026-154740（sqlite3 / libsqlite3-0 3.46.1-7+deb13u2，无修复）

### 17.1 发现与定性
- 2026-12-19 14:59 UTC，PR #650（head `587bc947`）的 `image` 作业在 `wxlike-server:ci` 上报 `HIGH findings present (4) and --fail-on includes HIGH`，`image scan: CRITICAL=0 (unfixed 0) HIGH=4 (unfixed 4)`（run `50499432845` / job `155820319194`）。
- 4 条 findings 为 2 个 CVE × 2 个包（`libsqlite3-0`、`sqlite3` 均 `3.46.1-7+deb13u2`，`Status: affected`，`FixedVersion=null`）：`CVE-2026-154739`（FTS5 NEAR 查询堆溢出）与 `CVE-2026-154740`（FTS5 堆溢出）。
- 该 PR 对 `containers/`、`Dockerfile`、依赖清单零改动；同日早先扫描已豁免既有 17 CVE / 62 包行，本次仅 Trivy DB 时点差异新报这 2 条，定性为 **Trivy DB 基线漂移**，非 PR 引入。

### 17.2 原始字段（取自 artifact `server-image-evidence`，非转述）
- 来源：CI run `50499432845` / job `155820319194`，扫描时刻 `2026-12-19T14:59:33Z`，`aquasec/trivy 0.70.0`，报告 `trivy-server-image.json` sha256 `fac0af131ee915c6d03447d180ca35804e85bd9ac1967d553368e32d9a7ceb6b`。
- 镜像：`wxlike-server:ci`（debian 13.8，基础镜像 `debian:trixie-slim@sha256:8aa5a7bf…44a0`）。
- 4 条 HIGH：`CVE-2026-154739` 与 `CVE-2026-154740` 各命中 `libsqlite3-0`、`sqlite3`，`InstalledVersion=3.46.1-7+deb13u2`，`Status=affected`，`FixedVersion=null`。

### 17.3 登记（与 §14/§15 同一有界例外机制）
- 条目追加在 `docs/security/image-vuln-exceptions.json` 末尾：两个 CVE 各登记 `[libsqlite3-0 3.46.1-7+deb13u2, sqlite3 3.46.1-7+deb13u2]`、`severity=HIGH`、`trivy_status=affected`、`fixed_version=null`、`registered_at=2026-12-19`、`expires_at=2027-01-18`、`owner=G16（OPS-IMAGE-SCAN-GATE）`。
- `counts` 同步：`exception_cves 17→19`、`exception_package_rows 62→66`、`high_unfixed 62→66`、`high_total 62→66`。
- `impact`：SQLite FTS5 堆溢出可致任意代码执行；容器非 root 10001:10001、根文件系统只读，运行期不暴露 FTS5 SQL 接口，实际可达性低。
- `why_unfixable`：Debian trixie 13.8 稳定源扫描时点无 FixedVersion（Status=affected）；`sqlite3 3.46.1-7+deb13u2` 为 trixie 源当前可用最新版本，Dockerfile `--only-upgrade` 无该包可升版本。
- 到期复核：2027-01-11（到期前 7 天）由 owner 用最新 Trivy DB 复扫；出现 FixedVersion 则升基础镜像并删除该条目，否则按 `review_policy` 续期并在此追加记录。到期未续：生成器退出 1 + Trivy 不再豁免，双重失败关闭。

## 18. 2026-12-20 到期前统一复核：19 条 trixie HIGH 仍无修复，续期至 2027-03-14

### 18.1 复核范围与方法
- 对象：`docs/security/image-vuln-exceptions.json` 全部 19 条 Debian trixie HIGH（66 个包行；原到期为 15 条 `2027-01-14` + 1 条 `2027-01-16` + 3 条 `2027-01-18`，避免 01-16/01-18 紧邻悬崖一并处理）。
- 证据：2026-12-20 逐条查阅 Debian Security Tracker 页面 `https://security-tracker.debian.org/tracker/<CVE>`，并交叉核对机器可读 `https://security-tracker.debian.org/tracker/data/json`（按源码包键控）。每条 `why_unfixable` 已写入对应 tracker URL、核查日期、状态与结论。

### 18.2 核查结果（19/19）
- **全部 19 条在 Debian trixie 稳定/安全源均为 `status=open`、`fixed_version=null`**，没有可安装的 trixie 定点修复版本。
- 当前镜像仍固定 `debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0`，4 个 Dockerfile digest 一致；本轮无代码/镜像变更，未触发 Trivy 重扫，仍沿用 2026-12-19 扫描报告 `trivy-server-image.json`（run `50499432845`，sha256 `fac0af131ee915c6d03447d180ca35804e85bd9ac1967d553368e32d9a7ceb6b`）作为包版本基线。

### 18.3 处置与续期
- **零删除、零新增、零放宽**：19 条均无 trixie 修复，不满足“升级后删除豁免”，不删除条目，不改 `--fail-on`，不设永久/空到期。
- 19 条 `expires_at` 统一续至 **2027-03-14**；`review_policy` 复审日统一为 **2027-03-07**；`counts` 保持 19 CVE / 66 包行，`packages` 与 `fixed_version=null` 不变；`ci/jobs/policy/known-gaps.json` 的最晚到期说明同步更新。
- 2027-03-07 复审要求：用最新 Trivy DB 复扫并再次核对 Debian tracker；一旦出现 trixie FixedVersion，升级基础镜像/`--only-upgrade` 包并删除对应豁免；仍无修复则留存新证据再登记新的明确到期日。到期未续仍由物化器失败关闭（负向验证：`--today 2027-03-15` 返回 exit 1）。

## 19. 2026-12-22 Trivy DB 刷新后新增 HIGH 登记：CVE-2026-144713（krb5 1.21.3-5+deb13u2 4 包，无修复）

### 19.1 发现与定性
- 2026-12-22 08:45 UTC，PR #714（head `56ef6214`）的 `image` 作业在 `wxlike-server:ci` 上报 `HIGH findings present (4) and --fail-on includes HIGH`，`image scan: CRITICAL=0 (unfixed 0) HIGH=4 (unfixed 4)`（run `51012193973`）。
- 4 条 findings 同属 `CVE-2026-144713`，命中 `libgssapi-krb5-2`、`libk5crypto3`、`libkrb5-3`、`libkrb5support0`（均 `1.21.3-5+deb13u2`，`Status=affected`，`FixedVersion=null`）。同 run 较早的 PR-A `image` 已通过（当时 Trivy DB 尚无此条），PR 对 `containers/`、`Dockerfile`、依赖清单零改动；定性为 **Trivy DB 基线漂移**，非 PR 引入。

### 19.2 原始字段（取自 artifact `server-image-evidence`，非转述）
- 来源：CI run `51012193973` / PR #714，扫描时刻 `2026-12-22T08:45:39Z`，`aquasec/trivy 0.70.0`，报告 `trivy-server-image.json` sha256 `6d63abba287c0fb7d3afc3dcda2568d6668ff60f81c12bd43b58364e591c90e4`。
- 镜像 `wxlike-server:ci`（debian 13.8，ImageID `sha256:e9e37e9d…c714a`，基础镜像 `debian:trixie-slim@sha256:8aa5a7bf…44a0`）。
- `Title: krb5: Unauthorized access via improper auth_to_local principal matching`；CWE-863；CVSS 3.1 `AV:N/AC:H/PR:L/UI:N/S:C/C:H/I:H/A:N` 8.2；Published `2026-12-15T06:20:26Z`。
- Debian Security Tracker（2026-12-22 查）：trixie `1.21.3-5+deb13u1` vulnerable、trixie (security) `1.21.3-5+deb13u2` vulnerable，fixed versions `(unfixed)`；无 trixie 修复版本。

### 19.3 登记（与 §14/§15/§17 同一有界例外机制）
- 条目追加在 `docs/security/image-vuln-exceptions.json` 末尾：`cve=CVE-2026-144713`、`severity=HIGH`、`packages=[libgssapi-krb5-2, libk5crypto3, libkrb5-3, libkrb5support0 @ 1.21.3-5+deb13u2]`、`trivy_status=affected`、`fixed_version=null`、`registered_at=2026-12-22`、`expires_at=2027-03-14`、`owner=G16（OPS-IMAGE-SCAN-GATE）`。
- `counts` 同步：`exception_cves 19→20`、`exception_package_rows 66→70`、`high_unfixed 66→70`、`high_total 66→70`。
- `impact`：MIT krb5 auth_to_local 规则匹配不当（CWE-863），恶意关联 realm 可签发误匹配规则的票据造成未授权访问；krb5 库由基础镜像/curl 等运行时依赖间接受引入，容器内不提供 Kerberos 服务端/客户端入口，非 root 10001:10001、根文件系统只读，实际可达性低。
- `why_unfixable`：Debian trixie security 源 `1.21.3-5+deb13u2` 无 FixedVersion（unfixed）；Dockerfile `--only-upgrade` 无该包可用修复版本。
- 到期复核：2027-03-07（到期前 7 天）由 owner 用最新 Trivy DB 复扫；出现 FixedVersion 则升基础镜像并删除该条目，否则按 `review_policy` 续期并在此追加记录。到期未续：生成器退出 1 + Trivy 不再豁免，双重失败关闭。

## 2026-12-23 追加：CVE-2026-144715（krb5，无 trixie 修复）

- CI run `51290657283`（#723 rebase 后）Trivy DB 时点更新新报 `CVE-2026-144715`（HIGH，unfixed），命中 `libgssapi-krb5-2` / `libk5crypto3` / `libkrb5-3` / `libkrb5support0` @ `1.21.3-5+deb13u2`。
- Debian security tracker（2026-12-23 查）显示 trixie 1.21.3-5+deb13u2 状态 vulnerable、fixed_version=null（unstable unfixed），基础镜像 digest 仍为 `8aa5a7bf…b44a0`，无可用 trixie 修复或更新镜像；按既有策略登记带明确到期日（2027-03-14）的逐包例外，不升级也无法删除该条目，到期失败关闭。
- 台账追加 `cve=CVE-2026-144715`、`severity=HIGH`、4 个包行、`fixed_version=null`、`registered_at=2026-12-23`、`owner=G16（OPS-IMAGE-SCAN-GATE）`；复扫实据见 PR #723 的 `server-image-evidence` artifact。
