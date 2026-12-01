# M-28 / M-37：移动端发布状态与文档真值

基线：`60895e18`。本批对应审计原文 M-28（没有 supported native replacement /
production mobile build）与 M-37（其他文档 drift）。

## M-28：移动端明确为 unsupported

审计证据：`ci/jobs/policy/known-gaps.json`、`ci/jobs/policy/disabled-jobs.json`
已登记 Flutter/Android/iOS 退役，但 `apps/mobile/lib/main.dart` 仍默认进入
`ProductionRoot`，容易被误读成可发布的移动端；同时没有任何一处机器可读的
“mobile supported”总声明。

本批落点：

- 新增 `ci/jobs/policy/mobile-support.json`：
  - `supported: false`
  - `shell: flutter-retired`
  - `native_shells: not-built`
  - `release_targets: []`
  - `gap: MOBILE-NATIVE-SHELLS`
- `known-gaps.json` 的 `MOBILE-NATIVE-SHELLS` 增加
  `support_status: "unsupported"`，evidence 明确“disabled CI job 不得当作 native
  parity 证据”，并指向 `mobile-support.json` / `docs/mobile-support.md`。
- 新增 `docs/mobile-support.md`：说明没有 APK/AAB/IPA 发布物、Flutter 退役原因、
  重新支持的四项条件。
- `apps/mobile/README.md` 顶部增加“发布状态：不受支持（unsupported）”横幅，
  保留历史构建说明但明确不能当发布证据。
- `apps/mobile/lib/main.dart` 的组合根注释明确“不是受支持的移动端发布入口，
  不得作为 native parity 证据”。
- `ci/jobs/tests/test_mobile_support.py` 四条测试：状态无发布目标；五个移动
  CI/release 作业都在退休台账；`MOBILE-NATIVE-SHELLS` 保持 open 且带
  unsupported 标记；README/main 不得自称 supported。

边界：本批没有创建原生 iOS/Android 壳，也没有恢复 Flutter 构建；
`MOBILE-NATIVE-SHELLS` 仍是 open，`DART-BINDGEN-RETIRED` 仍是 open。移动端
仍不在 release 目标内。

## M-37：文档历史/当前边界

| 文档 | 处置 |
|---|---|
| `docs/full-platform-delivery/README.md` | 顶部标明冻结于 `d0bef13`（2026-10-24）；“当前总册/100 卡”改为冻结时口径 + 当前 101 张台账 |
| `docs/full-platform-delivery/wxlike_full_development_guide-v2.md` | 顶部“历史设计包，不是当前实现状态”；Flutter/str0m/100 卡标为冻结时设计；任务索引 100 → 当前 101 张 |
| `AUDIT_REPORT_R5.md` | 顶部“历史审计快照，不是当前安全状态”；说明 100 项只指当轮，当前另有 4C/45H/52M 整改 |
| `docs/adminx.md` | `WXLIKE_ADMIN_PLATFORM_TOKEN` 统一为：身份治理必填、必须是 Admin audience 会话令牌、不能复用静态读面令牌；仅旧 reports 写面允许默认复用 |
| `docs/p5-report.md` | 真实声卡从 `需真机 + ✅` 改为 `未在真机验证 + ⚠️`，明确 `audio_frames` 不是“能听见声音”，不计入验收 |
| `docs/threat-model.md` | 标题改为 E2EE 威胁模型，顶部声明只覆盖 E2EE/传输/推送正文，不宣称覆盖全平台 |
| `third_party/reviews/patches/UP-LIVEKIT-RUSTSDK-access-token.md` | 本地 sha256 从过期的 `a2c3...` 同步为 registry 当前 `319c...` |
| `docs/ai-command-surface.md` | 顶部标为 2026-10-19 历史分析；当前计数改为 50 条命令 + 4 元工具 = 54 tools；18/18 标为当时快照 |

新增 `ci/jobs/tests/test_docs_truth.py`：

- delivery 包/R5 必须出现历史横幅和冻结基线；
- 任务卡数量必须与 `tasks.json` 当前 101 张一致；
- adminx 令牌口径必须同时出现“身份治理必填”“不能复用静态读面令牌”；
- p5 不得再出现“需真机 + ✅”，且必须写明未真机验证；
- threat-model 必须声明 E2EE 范围；
- LiveKit patchlog hash 必须等于 registry 的 `local_sha256`；
- AI 命令面文档计数必须等于 `CATALOG.len()` + `META_TOOLS.len()`。

## 测试

```text
python3 -m unittest ci/jobs/tests/test_mobile_support.py ci/jobs/tests/test_docs_truth.py -v
  12 passed
```

`docs/full-platform-delivery/checksums.json` 同步更新了
`README.md` 与 `wxlike_full_development_guide-v2.md` 两个 Git blob 摘要。

## 边界

- 本机无 Flutter/Dart SDK，未编译 `apps/mobile`；本批只加注释与文档，不改 Dart
  运行逻辑。移动端仍不是可发布目标。
- 文档历史横幅只做“标历史”，没有重写整本 3,600 行冻结总册；当前实现仍以
  仓库代码、CI 与 `docs/audit-*.md` 为准。
- `MOBILE-NATIVE-SHELLS` / `DART-BINDGEN-RETIRED` 未关闭；本批不声称原生移动
  端已可构建或已上真机。
