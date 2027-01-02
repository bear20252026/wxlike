# G16 CI job fragments

This directory is the **only** place G16 defines cloud CI. The files here are
workflow *fragments*: `compose.py` merges them into the workflow files under
`.github/workflows/`, which are owned by G00 (see
`integration-requests/G16/G16-01.yaml`). G16 never edits `.github/workflows/`
directly.

## Gate matrix (C0–C12)

| Gate | Job | Blocking | Executes when | What it proves |
|---|---|---|---|---|
| C0 | `select` | yes | always | Changed paths are classified; contract/CI changes force the full matrix；PR 小改动（<5000 行且未命中全量触发）走 quick 快车道 |
| C1 | `fmt` | yes | rust | `cargo fmt --check` |
| C2 | `clippy` | yes | rust | Full tier：`cargo clippy --workspace --all-targets --locked -- -D warnings`，并额外跑**生产目标** `cargo clippy --workspace --locked -- -D clippy::unwrap_used -D clippy::expect_used -D warnings`（不带 `--all-targets`，`#[cfg(test)]` 模块与 tests 目标不编译）；quick 快车道对 changed packages 先跑 `--all-targets` 常规 clippy，再逐包跑同样的生产目标 unwrap/expect 检查 |
| C3 | `test` | yes | rust | Full tier：workspace tests on Linux/Windows/macOS；quick 快车道仅 changed packages、ubuntu 单平台 |
| C4 | `contract` | yes | contract or rust | JSON contracts parse, entry/action IDs are unique, seed ↔ registry mapping is complete, API fixtures are stable |
| C5 | `native` | yes | rust | `cargo build --workspace --all-targets --locked` on all three OSes |
| C6 | `wasm` | yes\* | rust | WASM target compiles (`wxlike-client-web` on wasm32-unknown-unknown) **and** the JS package is produced (`scripts/build-wasm.sh`, wasm-pack pinned in CI). \*Consuming that package in `apps/desktop-web` is still open (G01-03 / G10); it blocks **release**, not day-to-day CI |
| C6b | `wasm-browser` | yes | rust | 浏览器验收：`wasm-pack test --headless --chrome crates/client-web` —— `tests/browser.rs` 的 wasm-bindgen-test 在真实 headless Chrome 里跑（IndexedDB 事务时序 / WebCrypto / fetch AbortSignal / Web Locks 跨 tab 互斥）。编译绿不等于能跑，这条是 G01-03 的 close_when |
| C7 | `ui` | yes | ui or desktop | 旧 UI 退役守卫：`OldUiRetirementTest` + `check-tauri-host.mjs`；新 UI 的 typecheck/test/build 由 C7b 覆盖 |
| C7b | `web-v2` | yes | ui | `apps/desktop-web` (React + Vite, G10): `npm ci` → typecheck → lint → test → build, plus `packages/mini-sdk` contract-parity tests |
| C8 | `mobile-android`, `mobile-ios` | yes\* | mobile, contract or rust | 原生移动端静态守卫：`mobile-android`（Kotlin + Compose 壳 `apps/mobile-android`，校验 FFI 契约与 native lib；签名 release APK 由 `.github/workflows/mobile-apk.yml` 承担）；`mobile-ios`（Swift + XcodeGen，非阻塞，见其 job 头注释）。原 Flutter `flutter`/`android`/`ios` 作业已随 `apps/mobile` 归档到 `archive/flutter-mobile`（ADR-29「−Dart」：uniffi-bindgen-dart 0.2.0 不支持 EventSink 回调）并在 P2-8 删除。 \*`mobile-ios` 非 required；`mobile-android` 为 required 静态守卫 |
| C9 | `desktop`, `desktop-package` | yes | desktop or ui | Tauri command tests; Windows/macOS/Linux installers; updater signature negative test; per-platform manifest with hashes |
| C10a | `audit-python` | yes | rust or ci | 纯 Python 快守卫（不装 Rust 工具链）：quality-gate diff、domain SQL 棘轮、ADR-28 扫描范围、progress snapshot、action pins、integration-requests、compose 新鲜度、`ci/jobs/tests` 与 `scripts/tests` 单测、native shell 边界 |
| C10b | `audit-rust` | yes | rust | Rust/cargo 重审计：typos、`cargo deny check advisories bans sources`（许可证不在闸内）、`cargo metadata --locked`（根与 `ui/src-tauri` 两个 lockfile）、dep_graph_guard、`cargo audit`（root and Tauri） |
| C11 | `coverage`, `unwrap`, `image`, `e2e`, `performance` | yes | rust, contract or ci | Incremental security-path coverage; `unwrap` 作业保留 `scripts/count_unwraps.py --fail-on-increase --details` 全仓生产基线单向下降统计，新增 `unwrap()/expect()` 的硬阻断由 C2 clippy 生产目标 `clippy::unwrap_used`/`clippy::expect_used` 承担（根 workspace 在 `clippy` 作业，独立 `ui/src-tauri` workspace 在 C9 `desktop` 作业）；container image constraints and smoke; HTTP e2e (success/empty/param/unauthorized/timeout/cancel/restart) and measured latency/throughput budgets |
| C12 | `pg-migration` | yes | rust | PostgreSQL 迁移冒烟与端口验收：`postgres:19.0` service container 上把 M010-M024 DDL 各连跑两次验幂等；M010 断言账本表/触发器/不可变表，M011-M018 断言身份/media 兼容视图、会话侧车回填与清理，M019-M022 断言消息/投递/关系 ACL/令牌序列号的表列索引并跑默认值与唯一约束冒烟，M023 断言导入控制表/状态 CHECK/CASCADE，M024 断言全量导入补齐的四张目标表；再跑 `pg_data_import_census.sh` 的快照形状普查（A1：快照 115 表 − 引擎账本 − 8 张现存 skip − `call_session` 运行期表 = 105 张计划表，`tables==verified==105` 且 skipped 为精确集合、理由非空）、`pg_data_import_full_shape.sh` 的空快照全量导入（105 表逐表回读 verified）、`pg_data_import_smoke.sh` 的 SQLite→COPY→摘要→续跑全链路、`import_ledger_wallets.py` 的 M013 回填链路和 `pg_restore_drill.sh` 的 pg_dump/psql 还原演练；最后在 `WXLIKE_TEST_PG_URL` 上跑 `domain::repo::` 的 `#[ignore]` PostgreSQL repo 测试。只证 DDL、导入与恢复在稳定版 PG 上成立，不代表 51 个旧 SQLite repo 已切 PG |
| C12b | `pg-integration` | yes | rust | 聚焦的 PostgreSQL 真实跑测（issue #545 阶段 3）：`postgres:19.0` service 上经 `scripts/pg_apply_root_migrations.sh` 应用 M010-M024 方言迁移（幂等重跑）并以 `APPLY_ASSERTS=1` 回放 `pg_migration_asserts*.sql`，再用 `WXLIKE_TEST_PG_URL` 跑 `ci/jobs/build/pg_platform_tests.sh`（crates/platform 的 `postgres_`/`pg_` 测试，0 个测试执行即失败）。与重型 `pg-migration`（另含全量数据导入与 pg_dump/psql 恢复演练、条件 `rust && full_tier`）互补：本作业仅受 rust 域标志驱动，常规 crates 变更（含 push quick 层）也跑 |
| C12c | `redis-integration` | yes | rust | 聚焦的 Redis 真实跑测（#684 Stage 3B-3f）：`redis:7-alpine` service 上以 `WXLIKE_TEST_REDIS_URL` 跑 `ci/jobs/build/redis_discovery_tests.sh`（固定 `--features redis --test redis_discovery_redis -- redis_ --test-threads=1`，覆盖 discovery presence/nearby 网格、摇一摇匹配、location_share 活跃会话、扫码 nonce；脚本严格校验 executed>0 / failed=0 / cargo rc=0，无 `|| true`）。与 PG 持久事实作业 `pg-integration` 互补，仅受 rust 域标志驱动，常规 crates/features/discovery 或 server 变更也跑 |
| — | `gate` | yes | always | Aggregates all of the above. Failed/cancelled dependencies fail; skipped dependencies pass only when C0 selected them out |

`C6` is deliberately split in two halves: the wasm job compiles every
workspace crate that declares a wasm32 target (today `wxlike-client-web`)
and runs `scripts/build-wasm.sh` to produce the JS package into
`packages/wasm-client` (wasm-pack pinned to v0.13.1; the job fails when the
package lacks `package.json` / `.wasm` / `.js` / `.d.ts`). The other half —
wiring that package into the `apps/desktop-web` build — belongs to G10 and is
tracked as `G01-03-WASM-CONSUMER` in `policy/known-gaps.json` (the G01 half,
`G01-03-WASM-PACKAGE`, is closed). The **release**
workflow calls `check_contracts.py --require-registry` and
`check_gaps.py --release`, which fails while any `blocks_release` gap is open —
since 2026-11-05 that is only `PAYMENT-CALLBACK-REPLAY`; the other gaps stay
`status: open` as work items without blocking publication.

## Unwrap/expect 守卫（#681）

旧守卫 `ci/jobs/build/check_added_unwraps.py` 配合
`ci/jobs/policy/unwrap-critical.json` 只在 diff 新增行上扫描关键生产路径的
`.unwrap()`/`.expect(`，已整体删除（避免孤儿策略/死配置）。接管方式分两层：

1. **硬阻断（clippy 原生 restriction lint，生产目标）**：
   - 根 workspace：`clippy` 作业在原有 `--all-targets` 常规 clippy 之外，
     full 档跑 `cargo clippy --workspace --locked -- -D clippy::unwrap_used
     -D clippy::expect_used -D warnings`，quick 档对每个 changed package 跑
     `cargo clippy --locked --manifest-path "$manifest" -- -D clippy::unwrap_used
     -D clippy::expect_used -D warnings`。两条命令都**不带 `--all-targets`**：
     默认目标只编译 lib/bin 生产代码，`#[cfg(test)]` 模块与 tests 目标不会启用
     test cfg、不会被 lint，测试代码里合法的 `.unwrap()` 不会误伤；原有
     `--all-targets` 步骤原样保留，测试目标仍受 `-D warnings` 约束。
   - 独立 workspace `ui/src-tauri`（根 `Cargo.toml` `exclude = ["ui"]`，根
     clippy 不覆盖）：`desktop` 作业安装 clippy component 后，在 C9 前端 bundle
     生成之后跑 `cargo clippy --locked --manifest-path ui/src-tauri/Cargo.toml --
     -D clippy::unwrap_used -D clippy::expect_used`（同样不带 `--all-targets`；
     只 deny 两个 restriction lint，不强加 `-D warnings`，否则会打扰 ui 树既有
     告警；同时 `tauri::generate_context!()` 需要 frontendDist 已存在）。
     `ui/src-tauri/**` 是 `policy/paths.json` 的 `full_matrix_triggers`，任何
     改动都强制 `full_tier=true`，而 desktop 作业的 `if` 含 `desktop || ui`，
     故该检查在 ui/src-tauri 变更时必跑。
2. **额外统计/防回潮（保留）**：`unwrap` 作业仍跑
   `python scripts/count_unwraps.py --fail-on-increase --details`，统计
   `crates/*/src`、`server/src`、`ui/src-tauri/src` 生产代码的 unwrap/expect
   总数并与 `scripts/unwrap-baseline.json` 单向基线对账；它不替代 clippy 硬阻断。

`ci/jobs/tests/test_unwrap_critical_policy.py` 钉住旧文件已删除、上述生产
clippy 命令在片段/生成物/真实 workflow 中存在且 flags 正确（生产命令不含
`--all-targets`），并钉住 `ui/src-tauri/**` 选择分类必开 desktop 作业。

## Path selection

`select_targets.py` maps a PR's changed files to targets (`rust`, `contract`,
`ui`, `mobile`, `desktop`, `ci`). The rules live in
`policy/paths.json`. Two rules matter:

- A change under `contracts/**`, `crates/types/**`, the root `Cargo.toml` /
  `Cargo.lock`, or `rust-toolchain*` sets `full=true` and runs every target.
  A contract change can never ride on a partial matrix. Editing a package's
  own `Cargo.toml` only selects that package.
- CI metadata (`ci/**`, `.github/**`, `integration-requests/**`) selects the
  `ci` target only. Editing a policy script or a test must not pay for the
  Rust/UI/desktop matrix; `test_ci.py` runs in the `audit-python` job when CI
  metadata or Rust changes select it（Rust/cargo 重审计在 `audit-rust`，仅 rust 域）。
- Unrecognised non-documentation files also force `full=true`. New top-level
  directories are not silently skipped.
- Documentation-only changes select nothing; `gate` passes with an explicit
  "no code targets" summary. 流程上纯说明文档（仅 `docs/**`、`*.md` 等 ignore 路径，
  不含代码/配置/脚本/workflow/契约）不走 PR、不进 CI，直接推送 `main`，见
  [`docs/direct-docs-merge.md`](../../docs/direct-docs-merge.md)；零散代码小改动应先在
  本地分支/worktree 累计 commit 凑批（≥100 行或完整可交付单元）后一次性 push + 开一个
  PR，见 [`docs/pr-batching-policy.md`](../../docs/pr-batching-policy.md)。代码+文档混合
  PR 仍按正常 PR + `gate` 合并，不受纯文档直推影响。

The classification is fail-safe: if `git diff` cannot be computed, `full=true`.
For the PR small-change fast lane, `ci/jobs/lib/gitdiff.py::diff_numstat` sums
added+deleted lines from `git diff --numstat <base>...<head>`; an unknown count
(binary `-`, parse/git failure) is `None` and falls back to full.
`apply_tier(result, event_name, changed_lines=None)` defaults to `None` and keeps
the old default-full behavior for existing callers/tests; only `main()` passes a
real base...head count. The threshold is strictly `< 5000` lines (4999 quick,
5000+ full) with **no file-count limit**; `small_change` and `changed_lines` are
written to the result JSON only, not to `GITHUB_OUTPUT`.

For a quick-tier Rust change, `select` emits the `Cargo.toml` manifests
owning the changed files. Both `test` and `clippy` run
`--manifest-path` for those packages only (ubuntu single platform on the PR
fast lane). Root `Cargo.toml`/`Cargo.lock`/`rust-toolchain*` changes set
`workspace_full=true` for reporting; on the PR fast lane this blocks `quick`
(see Validation tiers), while the `push` quick tier likewise skips the workspace
suite in favor of changed packages and the release tier runs the full suite.
A local-only workspace member/path-package addition (`full_trigger_overrides`
all `False`) stays `full=false`/`workspace_full=false` and may use the lane.

## Validation tiers

Path selection decides *which modules* run. The event decides *how wide* the
same module proof must be:

| Event | Tier | Rust test/native matrix | Integration / E2E / packaging |
| --- | --- | --- | --- |
| `pull_request`（默认 fail-safe） | `full`（粗粒度，`full_tier=true`） | `ubuntu-latest` + `windows-latest`（`test`/`native` 为 `fromJSON(platforms)`） | 经既有 `full_tier` AND 门打开（域标志满足时）；`desktop-package` 为静态三腿（含 macOS） |
| `pull_request`（小改动快车道，条件见下） | `quick`（`full_tier=false`） | `ubuntu-latest` only；`clippy`/`test` 仅 changed packages | deep 作业经 `full_tier=false` 跳过（`gate` 判为 explained skip） |
| push to `main` | quick | `ubuntu-latest` only | skipped（full-trigger 路径升级 full） |
| tag, manual `workflow_dispatch`, release `workflow_call` | full | Ubuntu + Windows + macOS | runs |

`select_targets.py --event-name` emits `full_tier` and the JSON `platforms`
list; the matrix jobs consume it through `fromJSON`. **PR 默认 fail-safe full**
（r42/ci）：本机 token 无 `workflow` scope、不能改 `.github/workflows/**`，故默认
PR 输出 `full_tier=true`（ubuntu+windows）复用基线 workflow 的 full 门；`platforms`
只收窄 `test`/`native` 两个动态矩阵。满足下方「PR 小改动快车道」条件时收窄为
`quick`/`full_tier=false`/ubuntu 单平台，同样只复用既有 `full_tier` AND 门，不新增
workflow 消费的 output。`push` 仍为 quick（PR 已验证同一棵树，合并后只做 Linux
复验）。更精细的 `pr_tier` + 动态 `desktop_matrix` 方案（PR 仅 linux+windows
打包、不含 macOS）存档于 `docs/patches/ci-pr-tier-proper.patch`，待 workflow scope
到位后应用；取舍、逐 job 清单与代价见 `docs/ci-triggers.md`。

Slow jobs gated to the full tier: `native`, `doc`, `wasm`, `wasm-browser`,
`desktop`, `desktop-package`, `pg-migration`, `image`, `ingest-image`, `e2e`,
`performance`, and `coverage`. Under the default coarse PR gate these open whenever
their domain flags (`rust`/`ci`/`ui`/`desktop`/`contract`) are true; on the PR fast
lane (`full_tier=false`) they are skipped as explained path-selected skips. `fmt`,
`clippy`, `test`, `contract`, `audit-python`, `audit-rust`, `unwrap`, `ui`,
`web-v2`, `mobile-android`, and `gate` run on their own domain conditions (or
unconditionally for `gate`).

`concurrency.cancel-in-progress: true` is set on `ci`, `security`, and
`audit`: a superseded push is cancelled instead of burning a full pipeline.

`security.yml` and `audit.yml` no longer run on every PR/push. The core
`security` chain (`classify`/`static`/`regression`/`gate`) runs on explicit
manual dispatch, release `workflow_call`, and a daily `schedule`
(`0 18 * * *` UTC = Beijing 02:00, off the release window); the `online`
advisory scan runs on dispatch + schedule (not on the release `workflow_call`,
which keeps release network-independent), and `release-review` stays
explicit-dispatch-only with `release_review` defaulting to `false`. `audit`
runs only on explicit manual dispatch and release `workflow_call`, with no
schedule. This keeps the PR fast lane to formatting, lint, changed package
tests, and the UI check, while release still gets the full security gate and
the daily schedule keeps offline/online scans and the long fuzz running
without a human.

## PR 小改动快车道（quick，仅 `pull_request`）

仅 `pull_request` 事件启用；**全部**满足下列条件才进入快车道，否则回落默认
fail-safe full：

- 未命中 `full_matrix_triggers`（`Cargo.toml`/`Cargo.lock`/`rust-toolchain*`/
  `.cargo/**`/`deny.toml`/`clippy.toml`/`_typos.toml`/`contracts/**`/`crates/types/**`/
  `composition/data-import/**`），且无 unclassified path；
- `result["full"] == False` 且 `workspace_full == False`；
- 变更行数已知且**严格 < 5000 行**（`diff_numstat` 的 added+deleted；4999 走快车道，
  5000 及以上走完整矩阵），**无文件数限制**。

统计来自 `ci/jobs/lib/gitdiff.py::diff_numstat`；未知/纯二进制/解析或 git 失败返回
`None` → fail-safe full。`apply_tier(result, event_name, changed_lines=None)` 默认
`None` 保持旧调用方/测试行为，仅 `main()` 真实 `base...head` diff 传行数。

**输出**：`tier="quick"`、`full_tier=false`、`platforms=["ubuntu-latest"]`；
`clippy`/`test` 仅 changed packages（单平台）。`small_change`/`changed_lines`
仅写入结果 JSON，不写 `GITHUB_OUTPUT`（键集合不变），不改 `.github/workflows/**`、
`ci/jobs/generated/**` 与 job fragment。

**跳过**（`full_tier=false` AND 门，`gate.py` 判为 explained skip）：`native`、`doc`、
`wasm`、`wasm-browser`、`pg-migration`、`coverage`、`image`、`ingest-image`、`e2e`、
`performance`、`desktop`、`desktop-package`。

**仍运行**：`fmt`、改动包 `clippy`/`test`、`contract`、`audit-python`（纯 Python
守卫，rust 或 ci 域）与 `audit-rust`（cargo 重审计，rust 域）、`unwrap`、
`pg-integration`/`redis-integration`（rust 变更时）、`ui`/`web-v2`/`mobile-android`
等按既有域标志或无条件运行的作业，以及恒跑的 `gate`。

**为何安全**：行数与路径分类只决定“收窄范围”，不降低 `gate` 唯一必需检查；deep 作业
被既有 `full_tier` AND 门显式跳过，并由 `gate.py::select_skips_job` 记为 path-selected
（explained skip），未解释的跳过仍会让 `gate` 变红；changed-package 的 `clippy`/`test`
用 `--manifest-path` 覆盖改动包，依赖方行为由 release 全量层承担。

**如何强制完整矩阵**：变更 ≥5000 行；触碰 full-matrix trigger 或 unclassified 路径
（即使 1 行也升级 `full` + 三平台 `FULL_PLATFORMS`）；真实 workspace 依赖图变化
（`workspace_full=true`；local workspace-only 成员/path 包调整除外）；或维护者用
`workflow_dispatch` 手动跑完整矩阵。本次**未实现 `ci:full` PR label 逃生口**。完整
三平台与 deep 作业的常规覆盖由 `workflow_dispatch` / release 流程承担。

## Caching and supply chain

- Rust caches are keyed by OS + toolchain version (`RUSTUP_TOOLCHAIN`) and
  separated per purpose (`clippy`, `test`, `native`, `doc`, `wasm`, `coverage`,
  `desktop`, `mobile-android`, `mobile-ios`, `e2e`, `performance`). No cross-purpose
  `restore-keys` exist.（P2-8：原 Flutter 作业的 `android`/`ios` 缓存键随作业删除，
  由原生 `mobile-android`/`mobile-ios` 键取代。）
- **Rust cache keys carry no manifest hash at all.** Our `key:` omits
  `hashFiles('Cargo.lock')`, and `add-rust-environment-hash-key: false` turns
  off `Swatinem/rust-cache`'s own hash of every `Cargo.toml` / `Cargo.lock`
  (that input defaults to `true`, so dropping our explicit hash was necessary
  but not sufficient). The toolchain is still pinned in `key:` through
  `env.RUSTUP_TOOLCHAIN`, which is the part of the environment hash that
  actually changes.
  Why: measured 2026-11-13, one lock set is 17 entries / 9.9 GB against a 10 GB
  repository quota (`actions/cache/usage` → `active_caches_size_in_bytes` =
  13233177255 with the leftover set included), so there is no room for a second
  set. A manifest edit used to mint a parallel set *and* force a full
  re-compile, because `rust-cache` treats a non-exact match as "restore, then
  pre-clean": `restore.ts` calls `cleanTargetDir(target, [], true)`, which
  empties `build/`, `.fingerprint/` and `deps/`. PR #393's run showed both
  halves — it saved 10 entries / 5.8 GB under its own ref, the repo went over
  quota, `main`'s `d7501379…` set was evicted, and the next `main` run logged
  `No cache found.` and took ~19 min instead of ~14. With a fully stable key a
  manifest edit is an exact match: no pre-clean, no re-compile, no second
  entry, and a PR run reads `main`'s entry instead of writing a 5.8 GB copy of
  its own. Cargo fingerprints artifacts on dependency versions, so reusing an
  entry across a manifest edit only recompiles what actually changed.
  **Trade-off:** a real external dependency change no longer gets a fresh key,
  so its delta is rebuilt on every run. Bump `prefix-key` (`v0-rust` →
  `v0-rust-1`, …) in the same PR that changes dependencies; the next run
  re-populates the entry once and later runs are exact matches again.
- **The retired Flutter SDK cache note (P2-8).** The `flutter` CI job and its
  `subosito/flutter-action` step were deleted when `apps/mobile` was archived to
  `archive/flutter-mobile` (ADR-29); CI no longer installs a Flutter SDK. The
  historical lesson — a 1.7 GB SDK cache entry crowded out Rust target entries
  under the 10 GB quota — is retained here so the cache policy is not re-litigated.
  The surviving native mobile jobs (`mobile-android`, `mobile-ios`) use Rust
  target caches only and do not cache a Flutter SDK; `mobile-android` additionally
  caches the Gradle User Home via `gradle/actions/setup-gradle@v4` (see the
  Gradle bullet below).
- **Six jobs deliberately do not cache their target directory**: `perf`
  (588 MB), `e2e` (588 MB), `wasm` (246 MB), `clippy` (445 MB), `doc` (445 MB)
  and `security-regression` (485 MB) — 2.8 GB. The first
  three measured a warm-vs-cold delta of ≈ 0 (run 43429818798 vs 43424145950);
  the last three are short (< 3 min warm) and run in parallel with
  `test`/`coverage`, so the minutes a cold run adds do not extend the
  critical path, which is `test (windows)` at ~20 min. Keeping them held the
  repository at ~11.4 GB against the 10 GB quota, so GitHub kept evicting the
  entries that *do* pay off. `desktop` was in the first cut of this list and
  was reverted: removing its cache took that job from 163 s to 440 s. The jobs
  that keep their cache are exactly the long ones: `test` (x3 OS), `native`
  (x3), `desktop` and `desktop-package` (x3), `coverage`, `mobile-android`.
- **Image layer caches use `mode=min`, not `mode=max`.** `mode=max` caches
  every intermediate build stage, which accumulated 17 `buildkit-blob-*`
  entries / 0.78 GB; `mode=min` keeps only the final image layers.
- Node caches use `apps/desktop-web/package-lock.json` (the retired `ui/package-lock.json` is gone)
  for the `web-v2`, `desktop`, `desktop-package` and `desktop-release` jobs;
  `packages/mini-sdk` has no dependencies, so no npm cache or lockfile is claimed
  for it. **Intentional npm-cache exception（有意不启用 npm 缓存）:** `mobile-android` and `mobile-ios`
  only run `node scripts/mobile/verify-bindings.mjs --skip-build`, which imports
  Node built-ins only (`fs`/`os`/`path`/`child_process`/`url`); there is no
  `package.json`/`package-lock.json` under `apps/mobile-android` or
  `apps/mobile-ios` and neither job runs `npm ci`. They deliberately do **not**
  set `cache: npm` — enabling it without a lockfile would warn or fail. This is
  pinned by `ci/jobs/tests/test_ci_cache_cleanup.py`.
- Gradle cache: the `mobile-android` job uses `gradle/actions/setup-gradle@v4`
  (40-hex SHA pinned in `policy/action-pins.json`) right after `setup-java`,
  caching the Gradle User Home (`~/.gradle/caches` and wrapper state) with a key
  derived from the Gradle build files and wrapper version; the action writes on
  the default branch and restores read-only on PRs. It is cache-only: the
  `testDebugUnitTest` and `assembleDebug` steps and their assertions are
  unchanged. The 10 GB repository cache quota above applies to Gradle entries
  too — prefer evicting stale entries over disabling the cache. The handwritten
  `.github/workflows/mobile-apk.yml` release workflow does not use this action
  yet (its `push: main` trigger is path-filtered; see the required-checks section).
- Every `uses:` is pinned to a 40-hex commit in `policy/action-pins.json`;
  `check_pins.py` also verifies the SHA is one of the policy's approved SHAs for
  that repository. `docker://` images must use `@sha256:`. npm tools such as
  `@tauri-apps/cli@2.9.0` are version-pinned in `policy/action-pins.json` and in
  the command line.
- `permissions` is `contents: read` at workflow level. Only jobs that need more
  opt in at job level (packages, id-token, attestations, release contents) and
  are listed in `policy/required-checks.json`.
- No required job uses `continue-on-error: true`. Coverage, unwrap, image, e2e
  and performance are blocking.

## Required checks

Branch protection on `main` requires exactly one context: `gate`. That is the
only shape this workflow can satisfy: `gate` runs with `if: always()` and
`build/gate.py` re-checks every job listed in `policy/required-checks.json`,
including the ones C0 path selection skipped. Registering those job names as
required checks instead would leave a path-scoped PR waiting forever on checks
that never start, and a matrix context renames itself on every matrix edit.

`policy/required-checks.json` stays the source of truth for *what `gate`
demands* - not for what GitHub's branch protection is configured with.

The same file names the protected environments: `production-release` for
`desktop-release` and `release` in `release.yml`. The former `mobile-release`
environment for the deleted Flutter `android-release`/`ios-release` jobs was
removed in P2-8; native Android signing is handled by
`.github/workflows/mobile-apk.yml` (fixed release keystore, certificate
assertions `CN=WxLike` / anti-assertion `CN=Android Debug`). Its `push: main`
trigger is path-filtered to the real APK inputs (`apps/mobile-android/**`,
`crates/**`, `Cargo.toml`/`Cargo.lock`, `rust-toolchain*`, `.cargo/**`,
`scripts/mobile/**`, and the workflow file itself); docs-only pushes
(`docs/**`, root `*.md`, `design/**`, …) no longer start the APK build, while
`workflow_dispatch` stays available. `server/**`, `apps/mobile-ios/**`,
`scripts/qa/android-arch-guard.sh` and `ci/jobs/mobile-android/**` were checked
and deliberately excluded (the workflow is self-contained and does not consume
them).

## Composition

```bash
# Render and validate everything without touching .github/
python ci/jobs/compose.py --check

# Write the composed workflows for review (G00 copies them into .github/)
python ci/jobs/compose.py --output-dir ci/jobs/generated
```

The base triggers, permissions and environment live in
`ci/jobs/workflows/*.workflow.yml`. Job bodies live in
`ci/jobs/<fragment>/job.yml`; an entry in `x-wxlike-fragments` may also name a
fragment file directly (`ci/jobs/build/web_v2.job.yml`). `x-wxlike-fragments`
declares the merge order; the key is removed from the output. Duplicate job
ids, unresolved `needs:` references and unpinned actions fail composition.

## Local verification

```bash
python -m unittest discover -s ci/jobs/tests -v
python ci/jobs/compose.py --check
python ci/jobs/build/select_targets.py --changed-file crates/core/src/lib.rs

# native e2e + restart + fault suites (build first)
cargo build --locked -p wxlike-server
WXLIKE_SERVER_BIN=target/debug/wxlike-server bash tests/e2e/ci.sh

# measured capacity; budgets are data, not prose
python tests/perf/run.py --server-bin target/debug/wxlike-server \
  --budgets ci/jobs/performance/budgets.json --evidence-dir /tmp/perf
```

The Python scripts use only the standard library. `compose.py` uses PyYAML,
which is installed in CI by the `audit-python` job. `--check-live` additionally
requires `.github/workflows` to be byte-identical to the composed output; G00
runs it after applying the files (the daily job only runs `--check`).

