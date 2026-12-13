# 14 · 质量门双层口径与本阶段基线（决策记录）

> 决策时间：2026-12-13。适用于 `build/prefill-server` 分支的 `audit` job。
> 背景：CI run `49058091942` 的 `audit` job 红在 C10 quality metrics，
> 但实测该步骤**没有设置 `CI_BASE_SHA`**，脚本默认解析到 `origin/main`（`b821c9e`），
> 扫的是整分支 582 文件 / 19 提交 / +58778 行的累计 diff；同一条命令用
> `CI_BASE_SHA=8f2fe96` 跑是 EXIT=0、全 0 增量。

## 1. 双层口径

| 层 | 基线 | 用途 | 是否阻断 |
| --- | --- | --- | --- |
| 增量（分支日常） | `8f2fe96`（本阶段基线，`CI_BASE_SHA` 显式钉住） | PR / push 的日常评审，只看本阶段新增改动 | 阻断 |
| 全量（合并/发布） | `origin/main`（当前 `b821c9e`） | 独立的 full audit job，持续跑 | 阻断**合并与发布**，不用增量绿冒充 |

规则：

1. 两个层都**不改阈值、不加 allowlist**。`--slack 5` 保持不变。
2. 全量层的红灯是分支级真实债务，登记为**合并阻塞**，只能靠热点真实重构消除。
3. 分支级债务里，`cognitive_total` 与 `impl_blocks_total` 是**跨文件求和**指标：
   纯拆文件不会让它们下降（决策点总数、`impl` 块总数不变）。这两项要过，只能靠
   真实降复杂度/合并 `impl`，不能靠拆文件假装。
4. **`audit` 只扫 Rust**（`crates/**`、`server/src/**`、`ui/src-tauri/src/**` 下的 `.rs`）。
   `apps/mobile-android/**/*.kt` 不在本门范围内；`PagesA.kt` 2189 行、`PagesD.kt` 1219 行
   属于 **Android 架构债（D7）**，由拆页任务单独跟踪，不许混进 `audit` 的解释里。

## 2. 本阶段红灯的真实构成（`--slack 5`，相对 `origin/main`）

- 5 个标量超容错：函数 >60 行 +8、魔法数字 +26、认知总量 +619、`impl` 总数 +42、`impl` 峰值 +8。
- 5 个名单红灯：新增 3 个 >100 复杂度函数（`client/.../handlers.rs::build_send_body`、
  `history/conv_search.rs::search`、`history/handlers.rs::send_message`）、
  2 个新认知热点（`redpackets.rs::create_red_packet`、`uploads.rs::upload_start`）。
- 21 项文件体量：16 个文件增长超 55 行；3 个新文件越过 800 行硬线
  （`translation/direct.rs`、`translation/hunyuan.rs`、`discovery_mount.rs`）。

完整归因与拆分方案见 `artifacts/agent-reports/quality-gate-triage.md`。

## 3. 同批次另外两条 CI 红的裁决

- **`ui (old-UI retirement guard)`**：不走"把 7 个 translate 命令塞进
  `NATIVE_PLATFORM_COMMANDS`"这条路。翻译是业务能力，收进 `core_dispatch` 的 action；
  若短期不可行，必须补齐 `NATIVE_PLATFORM_COMMANDS` + `ui/README.md` 命令面 +
  `known-gaps.json` 的 OLD-UI-RETIREMENT 台账（含 owner 签字/债务任务/期限/退出标准）
  三件套，否则就是静默放行。诊断见 `artifacts/agent-reports/ui-guard-translate-triage.md`。
- **`pg-migration`**：采用 A1——`call_session` 作为服务端运行期信令状态表，进显式 runtime
  清单从导入计划剔除；`group_mentions` 保留在导入计划（历史 @ 台账不可完整重建，丢弃即数据损失），
  census 断言改 **108**，并把 skipped 集合锁成精确清单（理由非空）。
  同时补 PG 侧 `group_mentions` 的列/主键/索引形状断言，以及 `users` 视图与 `identity_user`
  缺失的 `gender/region/phone` 三列——只改数字不算修完。
  诊断见 `artifacts/agent-reports/pg-census-triage.md`。
