# integration-requests/ 机读状态索引（2026-12-03）

> 本文件由治理复核生成，是 `integration-requests/` 120 份 YAML 的**逐卡状态索引**；
> 机读版见 [`index.json`](index.json)。YAML 仍是跨组交接协议源（CI 校验器 `ci/jobs/audit/check_integration_requests.py` 只校验可解析+身份键）。
> 状态口径：**closed**=关联 issue 已 completed 或 YAML 已写 `status: closed`（带 resolution 证据）；
> **landed**=issue 仍 open 但代码事实 LANDED（代码+接线+测试在 HEAD，验收未齐）；**open**=仍 PARTIAL/SEAM/RETIRED/待证据；**merged/archived** 本轮为 0。
> 代码事实权威源：`scripts/progress_snapshot.py`（verified_at 2026-12-01）；GitHub 开闭仅旁证，issue 闭 ≠ 验收过。

## 1. 总览

- YAML 总数：**120**（`find integration-requests -name '*.yaml' | wc -l`）；本轮**未删除/未物理移动**任何 YAML（理由见 §3）。
- 索引状态分布：**closed 20** / **landed 22** / **open 78**
- 处置分布：issue-closed-indexed-yaml-kept 5 / kept-open 78 / landed-code-pending-acceptance 22 / yaml-closed-annotated 15
- 其中 15 份证据充分的卡已在 YAML 内写 `status: closed` + `resolution:`（见 §2 标 ✅）；
  5 份关联 issue 已关闭但快照仍 PARTIAL/带残留（G00-01/02/03、G10-04、G16-01）**未写 YAML closed**，仅在本索引标 closed 并保留 caveat，避免假关闭。

## 2. 逐组索引

### G00（5 份：{'closed': 3, 'open': 2}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G00-01.yaml`](G00-01.yaml) | #99 | closed | PARTIAL | — | issue 已闭但 YAML 保留（代码事实/残留 caveat）；拆分/契约/所有权落地；PG 迁移未做（G00-04）；G06/G14 集成请求积压 ready-for-G00；外部引用 4 处 |
| [`G00-02.yaml`](G00-02.yaml) | #100 | closed | PARTIAL | — | issue 已闭但 YAML 保留（代码事实/残留 caveat）；拆分/契约/所有权落地；PG 迁移未做（G00-04）；G06/G14 集成请求积压 ready-for-G00；外部引用 4 处 |
| [`G00-03.yaml`](G00-03.yaml) | #101 | closed | PARTIAL | — | issue 已闭但 YAML 保留（代码事实/残留 caveat）；拆分/契约/所有权落地；PG 迁移未做（G00-04）；G06/G14 集成请求积压 ready-for-G00；外部引用 4 处 |
| [`G00-04.yaml`](G00-04.yaml) | #104 | open | PARTIAL | UNBLOCKED_READY | 保留 open；PG M010-M025 迁移链、导入器、19.0 CI 已落地；H-04 事务降级/H-28 原子装载/H-45 启动 schema 校验已修；生产拓扑、真实 19.0 run；外部引用 8 处 |
| [`reference-tier0-additions.yaml`](reference-tier0-additions.yaml) | #81 | open | — | — | 保留 open；外部引用 1 处 |

### G01（5 份：{'closed': 4, 'open': 1}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G01-01.yaml`](G01-01.yaml) | #102 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；类型/核心/UniFFI/生成落地；外部引用 3 处 |
| [`G01-02.yaml`](G01-02.yaml) | #105 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；类型/核心/UniFFI/生成落地；外部引用 3 处 |
| [`G01-03.yaml`](G01-03.yaml) | #106 | open | SEAM | — | 保留 open；client-web WASM 入口未打包进 desktop-web；外部引用 3 处 |
| [`G01-04.yaml`](G01-04.yaml) | #109 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；类型/核心/UniFFI/生成落地；外部引用 3 处 |
| [`G01-05.yaml`](G01-05.yaml) | #110 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；类型/核心/UniFFI/生成落地；外部引用 3 处 |

### G02（11 份：{'open': 11}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`103-identity-audience-fail-closed.yaml`](103-identity-audience-fail-closed.yaml) | #103 | open | PARTIAL | 待本 PR 合并后执行（合并权在所有者） | 保留 open；会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接 |
| [`108-relations-fail-closed.yaml`](108-relations-fail-closed.yaml) | #108 | open | PARTIAL | 待本 PR 合并后执行（合并权在所有者） | 保留 open；会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接 |
| [`114-prefs-surface-status.yaml`](114-prefs-surface-status.yaml) | #114 | open | PARTIAL | 信息同步为主，无需 G00 动作；账本行保持 blocked | 保留 open；会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接 |
| [`G02-01.yaml`](G02-01.yaml) | #103 | open | PARTIAL | HTTP 面已接线（本组自有 platform 文件），只剩平台/真机证据 | 保留 open；会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接；HEAD: `crates/features/identity/src/device.rs`、`crates/features/identity/src/session/mod.rs`；外部引用 3 处 |
| [`G02-02.yaml`](G02-02.yaml) | #108 | open | PARTIAL | 部分接线（群可见性 / 解散 / 跨域闸门已完成；发现面过滤待 G05） | 保留 open；会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接；HEAD: `crates/features/relations/src/friend.rs`、`crates/features/relations/src/prefs.rs`；外部引用 3 处 |
| [`G02-03.yaml`](G02-03.yaml) | #111 | open | PARTIAL | — | 保留 open；会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接；HEAD: `crates/features/security/src/device_keys.rs`、`crates/core/src/e2ee/mod.rs`；外部引用 4 处 |
| [`G02-04.yaml`](G02-04.yaml) | #113 | open | PARTIAL | — | 保留 open；会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接；HEAD: `crates/features/security/src/secrets.rs`；外部引用 3 处 |
| [`G02-05.yaml`](G02-05.yaml) | #114 | open | PARTIAL | 四面 HTTP 面已接线并绿（16 个用例 + identity 侧 2 个新增用例）； 下面 root_registration 里 status=requested 的三项由 G00 执行后本卡才可验收。
 | 保留 open；会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接；HEAD: `crates/features/identity/src/lib.rs`、`crates/features/identity/src/preferences.rs`；外部引用 6 处 |
| [`G02-06.yaml`](G02-06.yaml) | #112 | open | PARTIAL | — | 保留 open；会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接；HEAD: `crates/features/identity/src/login_challenge.rs`、`crates/features/identity/src/consent.rs` |
| [`G02-07.yaml`](G02-07.yaml) | #115 | open | PARTIAL | — | 保留 open；会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接；HEAD: `crates/features/identity/src/qr_login.rs` |
| [`G02-09-governance.yaml`](G02-09-governance.yaml) | — | open | PARTIAL | executed-pending-live-evidence | 保留 open；2026-11-19 域侧实现（identity/relations governance）；HTTP 面挂载/平台会话联动/users 表迁移编号待 G00 集成（G02-09-；外部引用 7 处 |

### G03（6 份：{'closed': 5, 'landed': 1}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G03-01.yaml`](G03-01.yaml) | #116 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；读扩散信箱/多设备/WS/未读落地；推送聚合已实现，APNs 未接；外部引用 3 处 |
| [`G03-02.yaml`](G03-02.yaml) | #118 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；读扩散信箱/多设备/WS/未读落地；推送聚合已实现，APNs 未接；外部引用 3 处 |
| [`G03-03.yaml`](G03-03.yaml) | #121 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；读扩散信箱/多设备/WS/未读落地；推送聚合已实现，APNs 未接；外部引用 3 处 |
| [`G03-04.yaml`](G03-04.yaml) | #123 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；读扩散信箱/多设备/WS/未读落地；推送聚合已实现，APNs 未接；外部引用 3 处 |
| [`G03-05.yaml`](G03-05.yaml) | #124 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；读扩散信箱/多设备/WS/未读落地；推送聚合已实现，APNs 未接；外部引用 3 处 |
| [`mars-backoff-calibration.yaml`](mars-backoff-calibration.yaml) | #123 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；读扩散信箱/多设备/WS/未读落地；推送聚合已实现，APNs 未接 |

### G04（6 份：{'landed': 6}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`122-chat-migration-backup-flip.yaml`](122-chat-migration-backup-flip.yaml) | #122 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；media_mount 装配、备份导入回滚落地；外部引用 1 处 |
| [`G04-01.yaml`](G04-01.yaml) | #117 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；media_mount 装配、备份导入回滚落地；外部引用 5 处 |
| [`G04-02.yaml`](G04-02.yaml) | #119 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；media_mount 装配、备份导入回滚落地；外部引用 3 处 |
| [`G04-03.yaml`](G04-03.yaml) | #120 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；media_mount 装配、备份导入回滚落地；外部引用 3 处 |
| [`G04-04.yaml`](G04-04.yaml) | #122 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；media_mount 装配、备份导入回滚落地；外部引用 3 处 |
| [`G04-05.yaml`](G04-05.yaml) | #125 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；media_mount 装配、备份导入回滚落地；外部引用 3 处 |

### G05（7 份：{'open': 7}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G05-01.yaml`](G05-01.yaml) | #126 | open | PARTIAL | — | 保留 open；朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）；HEAD: `crates/platform/src/moments.rs`、`crates/platform/src/db.rs`；外部引用 3 处 |
| [`G05-02.yaml`](G05-02.yaml) | #128 | open | PARTIAL | — | 保留 open；朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）；HEAD: `crates/platform/src/articles.rs`、`crates/platform/src/db.rs`；外部引用 3 处 |
| [`G05-03.yaml`](G05-03.yaml) | #131 | open | PARTIAL | — | 保留 open；朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）；HEAD: `crates/platform/src/favorites.rs`、`crates/platform/src/notes.rs`；外部引用 3 处 |
| [`G05-04.yaml`](G05-04.yaml) | #132 | open | PARTIAL | — | 保留 open；朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）；HEAD: `crates/platform/src/video_feed.rs`、`crates/platform/src/db.rs`；外部引用 3 处 |
| [`G05-05.yaml`](G05-05.yaml) | #135 | open | PARTIAL | — | 保留 open；朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）；HEAD: `crates/platform/src/content_index.rs`、`crates/platform/src/inbox.rs`；外部引用 3 处 |
| [`G05-06.yaml`](G05-06.yaml) | #129 | open | PARTIAL | — | 保留 open；朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）；HEAD: `crates/platform/src/status.rs`、`crates/platform/src/db.rs` |
| [`authz-matrix-additions.yaml`](authz-matrix-additions.yaml) | #135 | open | PARTIAL | — | 保留 open；朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）；外部引用 2 处 |

### G06（9 份：{'open': 9}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G06-01-ledger-append-only-ddl.yaml`](G06-01-ledger-append-only-ddl.yaml) | #127 | open | PARTIAL | executed-pending-pg-migration | 保留 open；commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与；外部引用 1 处 |
| [`G06-01.yaml`](G06-01.yaml) | #127 | open | PARTIAL | executed-pending-live-evidence | 保留 open；commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与；外部引用 5 处 |
| [`G06-02-payment-refresh.yaml`](G06-02-payment-refresh.yaml) | #130 | open | PARTIAL | executed-pending-live-evidence | 保留 open；commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与；外部引用 1 处 |
| [`G06-02-provider-callback.yaml`](G06-02-provider-callback.yaml) | #130 | open | PARTIAL | executed-pending-pg-migration | 保留 open；commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与；外部引用 1 处 |
| [`G06-02.yaml`](G06-02.yaml) | #130 | open | PARTIAL | executed-pending-live-evidence | 保留 open；commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与；外部引用 3 处 |
| [`G06-03.yaml`](G06-03.yaml) | #133 | open | PARTIAL | executed-pending-live-evidence | 保留 open；commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与；外部引用 4 处 |
| [`G06-04.yaml`](G06-04.yaml) | #134 | open | PARTIAL | executed-pending-live-evidence | 保留 open；commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与；外部引用 3 处 |
| [`G06-05.yaml`](G06-05.yaml) | #137 | open | PARTIAL | executed-pending-live-evidence | 保留 open；commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与；外部引用 4 处 |
| [`scenario-acceptance.yaml`](scenario-acceptance.yaml) | #134 | open | PARTIAL | — | 保留 open；commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与；外部引用 1 处 |

### G07（10 份：{'open': 10}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`143-service-order-store.yaml`](143-service-order-store.yaml) | #143 | open | PARTIAL | — | 保留 open；service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 |
| [`G07-01.yaml`](G07-01.yaml) | #136 | open | PARTIAL | — | 保留 open；service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实；外部引用 4 处 |
| [`G07-02.yaml`](G07-02.yaml) | #139 | open | PARTIAL | — | 保留 open；service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实；外部引用 4 处 |
| [`G07-03.yaml`](G07-03.yaml) | #140 | open | PARTIAL | — | 保留 open；service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实；外部引用 5 处 |
| [`G07-04.yaml`](G07-04.yaml) | #143 | open | PARTIAL | — | 保留 open；service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实；外部引用 3 处 |
| [`G07-05.yaml`](G07-05.yaml) | #144 | open | PARTIAL | — | 保留 open；service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实；外部引用 4 处 |
| [`G07-06.yaml`](G07-06.yaml) | #146 | open | PARTIAL | — | 保留 open；service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实；外部引用 3 处 |
| [`G07-07.yaml`](G07-07.yaml) | #148 | open | PARTIAL | — | 保留 open；service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实；外部引用 3 处 |
| [`G07-08.yaml`](G07-08.yaml) | #142 | open | PARTIAL | — | 保留 open；service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 |
| [`G07-09.yaml`](G07-09.yaml) | #138 | open | PARTIAL | — | 保留 open；service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 |

### G08（8 份：{'open': 8}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`141-package-supply-chain.yaml`](141-package-supply-chain.yaml) | #141 | open | PARTIAL | — | 保留 open；container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发 |
| [`G08-01.yaml`](G08-01.yaml) | #141 | open | PARTIAL | — | 保留 open；container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发；外部引用 4 处 |
| [`G08-02.yaml`](G08-02.yaml) | #145 | open | PARTIAL | — | 保留 open；container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发；外部引用 3 处 |
| [`G08-03.yaml`](G08-03.yaml) | #147 | open | PARTIAL | — | 保留 open；container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发；外部引用 3 处 |
| [`G08-04.yaml`](G08-04.yaml) | #149 | open | PARTIAL | — | 保留 open；container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发；外部引用 5 处 |
| [`G08-05.yaml`](G08-05.yaml) | #150 | open | PARTIAL | — | 保留 open；container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发；外部引用 4 处 |
| [`api-surface-subset.yaml`](api-surface-subset.yaml) | #147 | open | PARTIAL | — | 保留 open；container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发 |
| [`borrow-glass-easel.yaml`](borrow-glass-easel.yaml) | #150 | open | PARTIAL | — | 保留 open；container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发 |

### G09（7 份：{'open': 7}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G09-01.yaml`](G09-01.yaml) | #151 | open | PARTIAL | — | 保留 open；str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接；HEAD: `crates/rtc/src/compat.rs`、`crates/rtc/tests/compat.rs`；外部引用 3 处 |
| [`G09-02.yaml`](G09-02.yaml) | #153 | open | PARTIAL | — | 保留 open；str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接；HEAD: `crates/rtc/src/call_session/mod.rs`、`crates/rtc/src/call_store.rs`；外部引用 5 处 |
| [`G09-03.yaml`](G09-03.yaml) | #155 | open | PARTIAL | — | 保留 open；str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接；HEAD: `crates/rtc/src/media.rs`、`crates/rtc/src/device.rs`；外部引用 3 处 |
| [`G09-04.yaml`](G09-04.yaml) | #156 | open | PARTIAL | — | 保留 open；str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接；HEAD: `crates/rtc/src/e2ee.rs`、`crates/rtc/src/recording.rs`；外部引用 3 处 |
| [`G09-05.yaml`](G09-05.yaml) | #159 | open | PARTIAL | — | 保留 open；str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接；HEAD: `crates/rtc/src/live_session/mod.rs`、`crates/sfu/src/live.rs`；外部引用 3 处 |
| [`G09-06.yaml`](G09-06.yaml) | #153 | open | PARTIAL | — | 保留 open；str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接；HEAD: `crates/rtc/src/token.rs`；外部引用 1 处 |
| [`trtc-signaling-reference.yaml`](trtc-signaling-reference.yaml) | #153 | open | PARTIAL | — | 保留 open；str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接 |

### G10（6 份：{'landed': 5, 'closed': 1}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G10-01.yaml`](G10-01.yaml) | #152 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）；外部引用 4 处 |
| [`G10-02.yaml`](G10-02.yaml) | #154 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）；外部引用 3 处 |
| [`G10-03.yaml`](G10-03.yaml) | #157 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）；外部引用 3 处 |
| [`G10-04.yaml`](G10-04.yaml) | #158 | closed | LANDED | — | issue 已闭但 YAML 保留（代码事实/残留 caveat）；desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）；外部引用 3 处 |
| [`G10-05.yaml`](G10-05.yaml) | #161 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）；外部引用 3 处 |
| [`G10-06.yaml`](G10-06.yaml) | #160 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）；外部引用 1 处 |

### G11（5 份：{'landed': 5}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G11-01.yaml`](G11-01.yaml) | #162 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；wallet/files/mini/discover/video/calls 功能页+core-only 迁移层落地；外部引用 3 处 |
| [`G11-02.yaml`](G11-02.yaml) | #164 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；wallet/files/mini/discover/video/calls 功能页+core-only 迁移层落地；外部引用 3 处 |
| [`G11-03.yaml`](G11-03.yaml) | #167 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；wallet/files/mini/discover/video/calls 功能页+core-only 迁移层落地；外部引用 3 处 |
| [`G11-04.yaml`](G11-04.yaml) | #168 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；wallet/files/mini/discover/video/calls 功能页+core-only 迁移层落地；外部引用 3 处 |
| [`G11-05.yaml`](G11-05.yaml) | #170 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；wallet/files/mini/discover/video/calls 功能页+core-only 迁移层落地；外部引用 4 处 |

### G12（6 份：{'open': 6}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G12-01.yaml`](G12-01.yaml) | #163 | open | RETIRED | — | 保留 open；Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）；外部引用 4 处 |
| [`G12-02.yaml`](G12-02.yaml) | #165 | open | RETIRED | — | 保留 open；Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）；外部引用 4 处 |
| [`G12-03.yaml`](G12-03.yaml) | #166 | open | RETIRED | — | 保留 open；Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）；外部引用 4 处 |
| [`G12-04.yaml`](G12-04.yaml) | #169 | open | RETIRED | — | 保留 open；Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）；外部引用 4 处 |
| [`G12-05.yaml`](G12-05.yaml) | #171 | open | RETIRED | — | 保留 open；Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）；外部引用 4 处 |
| [`G12-06.yaml`](G12-06.yaml) | #173 | open | RETIRED | — | 保留 open；Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）；外部引用 1 处 |

### G13（6 份：{'open': 6}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G13-01.yaml`](G13-01.yaml) | #172 | open | RETIRED | requested | 保留 open；Flutter 退役（ADR-29）；团队卡未标退役；外部引用 3 处 |
| [`G13-02.yaml`](G13-02.yaml) | #175 | open | RETIRED | requested | 保留 open；Flutter 退役（ADR-29）；团队卡未标退役；外部引用 3 处 |
| [`G13-03.yaml`](G13-03.yaml) | #177 | open | RETIRED | requested | 保留 open；Flutter 退役（ADR-29）；团队卡未标退役；外部引用 3 处 |
| [`G13-04.yaml`](G13-04.yaml) | #179 | open | RETIRED | requested | 保留 open；Flutter 退役（ADR-29）；团队卡未标退役；外部引用 3 处 |
| [`G13-05.yaml`](G13-05.yaml) | #181 | open | RETIRED | requested | 保留 open；Flutter 退役（ADR-29）；团队卡未标退役；外部引用 3 处 |
| [`G13-06.yaml`](G13-06.yaml) | #174 | open | RETIRED | requested | 保留 open；Flutter 退役（ADR-29）；团队卡未标退役 |

### G14（6 份：{'open': 6}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`176-admin-authn-order.yaml`](176-admin-authn-order.yaml) | #176 | open | PARTIAL | — | 保留 open；RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N |
| [`G14-01.yaml`](G14-01.yaml) | #176 | open | PARTIAL | — | 保留 open；RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N；外部引用 3 处 |
| [`G14-02.yaml`](G14-02.yaml) | #178 | open | PARTIAL | — | 保留 open；RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N；外部引用 4 处 |
| [`G14-03.yaml`](G14-03.yaml) | #180 | open | PARTIAL | — | 保留 open；RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N；外部引用 4 处 |
| [`G14-04.yaml`](G14-04.yaml) | #182 | open | PARTIAL | — | 保留 open；RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N；外部引用 5 处 |
| [`G14-05.yaml`](G14-05.yaml) | #185 | open | PARTIAL | — | 保留 open；RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N；外部引用 3 处 |

### G15（5 份：{'landed': 5}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G15-01.yaml`](G15-01.yaml) | #183 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；50 命令目录、MCP tools/list+call、AuthGate+Policy 落地；外部引用 6 处 |
| [`G15-02.yaml`](G15-02.yaml) | #184 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；50 命令目录、MCP tools/list+call、AuthGate+Policy 落地；外部引用 3 处 |
| [`G15-03.yaml`](G15-03.yaml) | #186 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；50 命令目录、MCP tools/list+call、AuthGate+Policy 落地；外部引用 3 处 |
| [`G15-04.yaml`](G15-04.yaml) | #188 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；50 命令目录、MCP tools/list+call、AuthGate+Policy 落地；外部引用 3 处 |
| [`G15-05.yaml`](G15-05.yaml) | #190 | landed | LANDED | — | 代码 LANDED，待验收证据，保留 open；50 命令目录、MCP tools/list+call、AuthGate+Policy 落地；外部引用 3 处 |

### G16（5 份：{'closed': 1, 'open': 4}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G16-01.yaml`](G16-01.yaml) | #187 | closed | PARTIAL | — | issue 已闭但 YAML 保留（代码事实/残留 caveat）；CI 门禁/发布证据链/桌面打包落地；发布评审新鲜度守卫已落地（release check 核 commit 距离/评审日期，N6），但证据包本身仍过时（落后 298 commit；外部引用 5 处 |
| [`G16-02.yaml`](G16-02.yaml) | #189 | open | PARTIAL | — | 保留 open；CI 门禁/发布证据链/桌面打包落地；发布评审新鲜度守卫已落地（release check 核 commit 距离/评审日期，N6），但证据包本身仍过时（落后 298 commit；外部引用 3 处 |
| [`G16-03.yaml`](G16-03.yaml) | #191 | open | PARTIAL | — | 保留 open；CI 门禁/发布证据链/桌面打包落地；发布评审新鲜度守卫已落地（release check 核 commit 距离/评审日期，N6），但证据包本身仍过时（落后 298 commit；外部引用 4 处 |
| [`G16-04.yaml`](G16-04.yaml) | #192 | open | PARTIAL | — | 保留 open；CI 门禁/发布证据链/桌面打包落地；发布评审新鲜度守卫已落地（release check 核 commit 距离/评审日期，N6），但证据包本身仍过时（落后 298 commit；外部引用 3 处 |
| [`G16-05.yaml`](G16-05.yaml) | #194 | open | PARTIAL | — | 保留 open；CI 门禁/发布证据链/桌面打包落地；发布评审新鲜度守卫已落地（release check 核 commit 距离/评审日期，N6），但证据包本身仍过时（落后 298 commit；外部引用 5 处 |

### G17（7 份：{'closed': 6, 'open': 1}）

| YAML 卡 | issue | 索引状态 | 快照 | IR YAML status | 证据 / 处置 |
| --- | --- | --- | --- | --- | --- |
| [`G17-01.yaml`](G17-01.yaml) | #193 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；威胁模型/越权/滥用/模糊测试 51 条、来源审查落地；评审证据过时（N6）；HEAD: `tools/source-audit/README.md`、`third_party/reviews/registry.json`；外部引用 3 处 |
| [`G17-02.yaml`](G17-02.yaml) | #195 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；威胁模型/越权/滥用/模糊测试 51 条、来源审查落地；评审证据过时（N6）；HEAD: `security/advisory-policy/policy.json`、`security/advisory-policy/advisories.json`；外部引用 3 处 |
| [`G17-03.yaml`](G17-03.yaml) | #196 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；威胁模型/越权/滥用/模糊测试 51 条、来源审查落地；评审证据过时（N6）；HEAD: `security/threat-model/README.md`、`security/threat-model/authz-matrix.json`；外部引用 5 处 |
| [`G17-04.yaml`](G17-04.yaml) | #197 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；威胁模型/越权/滥用/模糊测试 51 条、来源审查落地；评审证据过时（N6）；HEAD: `tests/security/tests/fuzz.rs`、`tests/security/tests/web.rs`；外部引用 4 处 |
| [`G17-05.yaml`](G17-05.yaml) | #198 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；威胁模型/越权/滥用/模糊测试 51 条、来源审查落地；评审证据过时（N6）；HEAD: `security/release-reviews/README.md`、`security/release-reviews/blockers.json`；外部引用 4 处 |
| [`G17-06-rusqlite-sqlite3-migration.yaml`](G17-06-rusqlite-sqlite3-migration.yaml) | #193 | closed | LANDED | closed | ✅ 已写 status:closed+resolution；威胁模型/越权/滥用/模糊测试 51 条、来源审查落地；评审证据过时（N6）；HEAD: `Cargo.toml`、`Cargo.lock` |
| [`borrow-public-research.yaml`](borrow-public-research.yaml) | #98 | open | — | — | 保留 open；外部引用 1 处 |

## 3. 本轮减量动作与“为何不物理合并/归档/删除”

### 3.1 关闭（YAML 写 status:closed + resolution）— 15 份

- `integration-requests/G01/G01-01.yaml` ← issue #102 closed 2026-10-24，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G01/G01-02.yaml` ← issue #105 closed 2026-10-24，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G01/G01-04.yaml` ← issue #109 closed 2026-10-24，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G01/G01-05.yaml` ← issue #110 closed 2026-10-24，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G03/G03-01.yaml` ← issue #116 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G03/G03-02.yaml` ← issue #118 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G03/G03-03.yaml` ← issue #121 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G03/G03-04.yaml` ← issue #123 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G03/mars-backoff-calibration.yaml` ← issue #123 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G17/G17-01.yaml` ← issue #193 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G17/G17-02.yaml` ← issue #195 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G17/G17-03.yaml` ← issue #196 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G17/G17-04.yaml` ← issue #197 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G17/G17-05.yaml` ← issue #198 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。
- `integration-requests/G17/G17-06-rusqlite-sqlite3-migration.yaml` ← issue #193 closed 2026-10-25，快照 LANDED；resolution 已写入 YAML。

### 3.2 合并（merged_into）— 0 份

13 个“同一身份键多文件”簇（如 G02 的 `G02-01.yaml`↔`103-*.yaml`、G06-02 三视角、G09-02/G09-06/trtc 参照）
经内容比对相似度仅 0.02–0.13，是**代际/角色互补**（主卡 / 编号 handoff / 外部参照输入），不是字节或语义重复；
且被 `docs/full-platform-delivery/teams/Gxx.md`、`wxlike_full_development_guide-v2.md`、代码注释/测试、
`ci/jobs/tests/test_ci.py`（`G17/G17-05.yaml` 分类样例）、`ci/jobs/ACCEPTANCE.md`（`G16/G16-01.yaml`）引用。
CI 校验器 `check_integration_requests.py` 为纯格式校验（rglob 递归），合并/删除需同步改引用方，而本轮硬约束禁止改 `ci/`、`crates/`、`third_party/`。故**不做物理合并**，保留全部文件，状态在本索引统一收敛。

### 3.3 归档（move to archive/）— 0 份

按硬约束“纯重复且无引用的才能归档”，逐文件 `git grep -lF <basename> HEAD -- . ':!integration-requests'` 核查：
零外部文件名引用的 17 份（如 `G02/103-*.yaml`、`G03/mars-backoff-calibration.yaml`、`G17/G17-06-*.yaml` 等）
仍被 `integration-requests/README.md`、`DELIVERY-2026-10-24-borrow-inputs.md` 内部引用，或本身是 open 卡的主卡/互补输入（如 G02-06/07、G05-06、G07-08/09、G13-06），**不满足“纯重复且无引用”**，故不移动。
`G00/G00-04.yaml` 归 PB 迁移台账代理，本轮**未触碰**（其工作树改动来自该代理）。

### 3.4 保留但仍过期 / 未完成（索引 status=open 或 landed 但验收未齐）

这些卡**保留在现行目录**（不归档、不关闭），原因是代码事实仍 PARTIAL/SEAM/RETIRED 或待外部证据：

- `integration-requests/G00/G00-04.yaml`（#104，open/PARTIAL）：PG M010-M025 迁移链、导入器、19.0 CI 已落地；H-04 事务降级/H-28 原子装载/H-45 启动 schema 校验已修；生产拓扑、真实 19.0 run、真实快照演练未完成
- `integration-requests/G00/reference-tier0-additions.yaml`（#81，open/—）：无快照映射，按交接卡保留
- `integration-requests/G01/G01-03.yaml`（#106，open/SEAM）：client-web WASM 入口未打包进 desktop-web
- `integration-requests/G02/103-identity-audience-fail-closed.yaml`（#103，open/PARTIAL）：会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接
- `integration-requests/G02/108-relations-fail-closed.yaml`（#108，open/PARTIAL）：会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接
- `integration-requests/G02/114-prefs-surface-status.yaml`（#114，open/PARTIAL）：会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接
- `integration-requests/G02/G02-01.yaml`（#103，open/PARTIAL）：会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接
- `integration-requests/G02/G02-02.yaml`（#108，open/PARTIAL）：会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接
- `integration-requests/G02/G02-03.yaml`（#111，open/PARTIAL）：会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接
- `integration-requests/G02/G02-04.yaml`（#113，open/PARTIAL）：会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接
- `integration-requests/G02/G02-05.yaml`（#114，open/PARTIAL）：会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接
- `integration-requests/G02/G02-06.yaml`（#112，open/PARTIAL）：会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接
- `integration-requests/G02/G02-07.yaml`（#115，open/PARTIAL）：会话/关系/拉黑/群管理落地；G02-09 治理域已实现（封禁/解封/撤设备/群治理+元数据视图，38 测试）；E2EE 库就绪新 UI 未接
- `integration-requests/G02/G02-09-governance.yaml`（#—，open/PARTIAL）：2026-11-19 域侧实现（identity/relations governance）；HTTP 面挂载/平台会话联动/users 表迁移编号待 G00 集成（G02-09-governance.yaml ready-for-G00）
- `integration-requests/G03/G03-05.yaml`（#124，landed/LANDED）：读扩散信箱/多设备/WS/未读落地；推送聚合已实现，APNs 未接
- `integration-requests/G04/122-chat-migration-backup-flip.yaml`（#122，landed/LANDED）：media_mount 装配、备份导入回滚落地
- `integration-requests/G04/G04-01.yaml`（#117，landed/LANDED）：media_mount 装配、备份导入回滚落地
- `integration-requests/G04/G04-02.yaml`（#119，landed/LANDED）：media_mount 装配、备份导入回滚落地
- `integration-requests/G04/G04-03.yaml`（#120，landed/LANDED）：media_mount 装配、备份导入回滚落地
- `integration-requests/G04/G04-04.yaml`（#122，landed/LANDED）：media_mount 装配、备份导入回滚落地
- `integration-requests/G04/G04-05.yaml`（#125，landed/LANDED）：media_mount 装配、备份导入回滚落地
- `integration-requests/G05/G05-01.yaml`（#126，open/PARTIAL）：朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）
- `integration-requests/G05/G05-02.yaml`（#128，open/PARTIAL）：朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）
- `integration-requests/G05/G05-03.yaml`（#131，open/PARTIAL）：朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）
- `integration-requests/G05/G05-04.yaml`（#132，open/PARTIAL）：朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）
- `integration-requests/G05/G05-05.yaml`（#135，open/PARTIAL）：朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）
- `integration-requests/G05/G05-06.yaml`（#129，open/PARTIAL）：朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）
- `integration-requests/G05/authz-matrix-additions.yaml`（#135，open/PARTIAL）：朋友圈/收藏/贴纸/搜索落地；内容治理 admin 端点不存在（G14-03 上游缺口）
- `integration-requests/G06/G06-01-ledger-append-only-ddl.yaml`（#127，open/PARTIAL）：commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与对账后台作业），PAYMENT-CALLBACK-REPLAY 已关闭；七个集成请求 executed-pending-
- `integration-requests/G06/G06-01.yaml`（#127，open/PARTIAL）：commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与对账后台作业），PAYMENT-CALLBACK-REPLAY 已关闭；七个集成请求 executed-pending-
- `integration-requests/G06/G06-02-payment-refresh.yaml`（#130，open/PARTIAL）：commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与对账后台作业），PAYMENT-CALLBACK-REPLAY 已关闭；七个集成请求 executed-pending-
- `integration-requests/G06/G06-02-provider-callback.yaml`（#130，open/PARTIAL）：commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与对账后台作业），PAYMENT-CALLBACK-REPLAY 已关闭；七个集成请求 executed-pending-
- `integration-requests/G06/G06-02.yaml`（#130，open/PARTIAL）：commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与对账后台作业），PAYMENT-CALLBACK-REPLAY 已关闭；七个集成请求 executed-pending-
- `integration-requests/G06/G06-03.yaml`（#133，open/PARTIAL）：commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与对账后台作业），PAYMENT-CALLBACK-REPLAY 已关闭；七个集成请求 executed-pending-
- `integration-requests/G06/G06-04.yaml`（#134，open/PARTIAL）：commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与对账后台作业），PAYMENT-CALLBACK-REPLAY 已关闭；七个集成请求 executed-pending-
- `integration-requests/G06/G06-05.yaml`（#137，open/PARTIAL）：commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与对账后台作业），PAYMENT-CALLBACK-REPLAY 已关闭；七个集成请求 executed-pending-
- `integration-requests/G06/scenario-acceptance.yaml`（#134，open/PARTIAL）：commerce+ledger 域实现+测试完整；回调+全部动作面已挂载（2026-11-19：通用动作面/旧 webhook 入口/audience 闸门/真实群成员端口/到期与对账后台作业），PAYMENT-CALLBACK-REPLAY 已关闭；七个集成请求 executed-pending-
- `integration-requests/G07/143-service-order-store.yaml`（#143，open/PARTIAL）：service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 503 拒绝面（真实适配器待接）；购物/游戏 provider 未接
- `integration-requests/G07/G07-01.yaml`（#136，open/PARTIAL）：service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 503 拒绝面（真实适配器待接）；购物/游戏 provider 未接
- `integration-requests/G07/G07-02.yaml`（#139，open/PARTIAL）：service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 503 拒绝面（真实适配器待接）；购物/游戏 provider 未接
- `integration-requests/G07/G07-03.yaml`（#140，open/PARTIAL）：service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 503 拒绝面（真实适配器待接）；购物/游戏 provider 未接
- `integration-requests/G07/G07-04.yaml`（#143，open/PARTIAL）：service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 503 拒绝面（真实适配器待接）；购物/游戏 provider 未接
- `integration-requests/G07/G07-05.yaml`（#144，open/PARTIAL）：service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 503 拒绝面（真实适配器待接）；购物/游戏 provider 未接
- `integration-requests/G07/G07-06.yaml`（#146，open/PARTIAL）：service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 503 拒绝面（真实适配器待接）；购物/游戏 provider 未接
- `integration-requests/G07/G07-07.yaml`（#148，open/PARTIAL）：service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 503 拒绝面（真实适配器待接）；购物/游戏 provider 未接
- `integration-requests/G07/G07-08.yaml`（#142，open/PARTIAL）：service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 503 拒绝面（真实适配器待接）；购物/游戏 provider 未接
- `integration-requests/G07/G07-09.yaml`（#138，open/PARTIAL）：service-catalog 已挂载；discovery（扫码/二维码/附近）2026-11-19 接线；vision/translation 编排面已挂载但无供应商凭据=诚实 503 拒绝面（真实适配器待接）；购物/游戏 provider 未接
- `integration-requests/G08/141-package-supply-chain.yaml`（#141，open/PARTIAL）：container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发布诚实 501（缺签名上传流式核心与离线根密钥）；SEAM 登记已移除
- `integration-requests/G08/G08-01.yaml`（#141，open/PARTIAL）：container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发布诚实 501（缺签名上传流式核心与离线根密钥）；SEAM 登记已移除
- `integration-requests/G08/G08-02.yaml`（#145，open/PARTIAL）：container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发布诚实 501（缺签名上传流式核心与离线根密钥）；SEAM 登记已移除
- `integration-requests/G08/G08-03.yaml`（#147，open/PARTIAL）：container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发布诚实 501（缺签名上传流式核心与离线根密钥）；SEAM 登记已移除
- `integration-requests/G08/G08-04.yaml`（#149，open/PARTIAL）：container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发布诚实 501（缺签名上传流式核心与离线根密钥）；SEAM 登记已移除
- `integration-requests/G08/G08-05.yaml`（#150，open/PARTIAL）：container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发布诚实 501（缺签名上传流式核心与离线根密钥）；SEAM 登记已移除
- `integration-requests/G08/api-surface-subset.yaml`（#147，open/PARTIAL）：container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发布诚实 501（缺签名上传流式核心与离线根密钥）；SEAM 登记已移除
- `integration-requests/G08/borrow-glass-easel.yaml`（#150，open/PARTIAL）：container/dpage/miniapps 2026-11-19 经 mini_runtime 真实接线（审核目录搜索/推荐、包检视、根信任验签、容器沙箱启动）；安装/签包发布诚实 501（缺签名上传流式核心与离线根密钥）；SEAM 登记已移除
- `integration-requests/G09/G09-01.yaml`（#151，open/PARTIAL）：str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接
- `integration-requests/G09/G09-02.yaml`（#153，open/PARTIAL）：str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接
- `integration-requests/G09/G09-03.yaml`（#155，open/PARTIAL）：str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接
- `integration-requests/G09/G09-04.yaml`（#156，open/PARTIAL）：str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接
- `integration-requests/G09/G09-05.yaml`（#159，open/PARTIAL）：str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接
- `integration-requests/G09/G09-06.yaml`（#153，open/PARTIAL）：str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接
- `integration-requests/G09/trtc-signaling-reference.yaml`（#153，open/PARTIAL）：str0m 媒体+房间制+直播控制面+信令落地；ADR-25 门禁对齐但 LiveKit sidecar 未接
- `integration-requests/G10/G10-01.yaml`（#152，landed/LANDED）：desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）
- `integration-requests/G10/G10-02.yaml`（#154，landed/LANDED）：desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）
- `integration-requests/G10/G10-03.yaml`（#157，landed/LANDED）：desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）
- `integration-requests/G10/G10-05.yaml`（#161，landed/LANDED）：desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）
- `integration-requests/G10/G10-06.yaml`（#160，landed/LANDED）：desktop-web 262 测试、核心装配/会话边界/历史分页落地；旧 UI 与 raw IPC 已退役（功能等价待补）
- `integration-requests/G11/G11-01.yaml`（#162，landed/LANDED）：wallet/files/mini/discover/video/calls 功能页+core-only 迁移层落地
- `integration-requests/G11/G11-02.yaml`（#164，landed/LANDED）：wallet/files/mini/discover/video/calls 功能页+core-only 迁移层落地
- `integration-requests/G11/G11-03.yaml`（#167，landed/LANDED）：wallet/files/mini/discover/video/calls 功能页+core-only 迁移层落地
- `integration-requests/G11/G11-04.yaml`（#168，landed/LANDED）：wallet/files/mini/discover/video/calls 功能页+core-only 迁移层落地
- `integration-requests/G11/G11-05.yaml`（#170，landed/LANDED）：wallet/files/mini/discover/video/calls 功能页+core-only 迁移层落地
- `integration-requests/G12/G12-01.yaml`（#163，open/RETIRED）：Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）
- `integration-requests/G12/G12-02.yaml`（#165，open/RETIRED）：Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）
- `integration-requests/G12/G12-03.yaml`（#166，open/RETIRED）：Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）
- `integration-requests/G12/G12-04.yaml`（#169，open/RETIRED）：Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）
- `integration-requests/G12/G12-05.yaml`（#171，open/RETIRED）：Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）
- `integration-requests/G12/G12-06.yaml`（#173，open/RETIRED）：Flutter 退役（ADR-29）；原生壳未建（MOBILE-NATIVE-SHELLS）
- `integration-requests/G13/G13-01.yaml`（#172，open/RETIRED）：Flutter 退役（ADR-29）；团队卡未标退役
- `integration-requests/G13/G13-02.yaml`（#175，open/RETIRED）：Flutter 退役（ADR-29）；团队卡未标退役
- `integration-requests/G13/G13-03.yaml`（#177，open/RETIRED）：Flutter 退役（ADR-29）；团队卡未标退役
- `integration-requests/G13/G13-04.yaml`（#179，open/RETIRED）：Flutter 退役（ADR-29）；团队卡未标退役
- `integration-requests/G13/G13-05.yaml`（#181，open/RETIRED）：Flutter 退役（ADR-29）；团队卡未标退役
- `integration-requests/G13/G13-06.yaml`（#174，open/RETIRED）：Flutter 退役（ADR-29）；团队卡未标退役
- `integration-requests/G14/176-admin-authn-order.yaml`（#176，open/PARTIAL）：RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N2/N3，缺口 ADMIN-NOT-DEPLOYED 已显式登记）
- `integration-requests/G14/G14-01.yaml`（#176，open/PARTIAL）：RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N2/N3，缺口 ADMIN-NOT-DEPLOYED 已显式登记）
- `integration-requests/G14/G14-02.yaml`（#178，open/PARTIAL）：RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N2/N3，缺口 ADMIN-NOT-DEPLOYED 已显式登记）
- `integration-requests/G14/G14-03.yaml`（#180，open/PARTIAL）：RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N2/N3，缺口 ADMIN-NOT-DEPLOYED 已显式登记）
- `integration-requests/G14/G14-04.yaml`（#182，open/PARTIAL）：RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N2/N3，缺口 ADMIN-NOT-DEPLOYED 已显式登记）
- `integration-requests/G14/G14-05.yaml`（#185，open/PARTIAL）：RBAC/审计/幂等真实（d1/d2/d3 打真平台）；域侧动作全 fixture、上游端点不存在（目标已纠正 G02-09/G08-01/G07-04/G06-03）、未部署（N2/N3，缺口 ADMIN-NOT-DEPLOYED 已显式登记）
- `integration-requests/G15/G15-01.yaml`（#183，landed/LANDED）：50 命令目录、MCP tools/list+call、AuthGate+Policy 落地
- `integration-requests/G15/G15-02.yaml`（#184，landed/LANDED）：50 命令目录、MCP tools/list+call、AuthGate+Policy 落地
- `integration-requests/G15/G15-03.yaml`（#186，landed/LANDED）：50 命令目录、MCP tools/list+call、AuthGate+Policy 落地
- `integration-requests/G15/G15-04.yaml`（#188，landed/LANDED）：50 命令目录、MCP tools/list+call、AuthGate+Policy 落地
- `integration-requests/G15/G15-05.yaml`（#190，landed/LANDED）：50 命令目录、MCP tools/list+call、AuthGate+Policy 落地
- `integration-requests/G16/G16-02.yaml`（#189，open/PARTIAL）：CI 门禁/发布证据链/桌面打包落地；发布评审新鲜度守卫已落地（release check 核 commit 距离/评审日期，N6），但证据包本身仍过时（落后 298 commit，待重新评审）；设备证据缺
- `integration-requests/G16/G16-03.yaml`（#191，open/PARTIAL）：CI 门禁/发布证据链/桌面打包落地；发布评审新鲜度守卫已落地（release check 核 commit 距离/评审日期，N6），但证据包本身仍过时（落后 298 commit，待重新评审）；设备证据缺
- `integration-requests/G16/G16-04.yaml`（#192，open/PARTIAL）：CI 门禁/发布证据链/桌面打包落地；发布评审新鲜度守卫已落地（release check 核 commit 距离/评审日期，N6），但证据包本身仍过时（落后 298 commit，待重新评审）；设备证据缺
- `integration-requests/G16/G16-05.yaml`（#194，open/PARTIAL）：CI 门禁/发布证据链/桌面打包落地；发布评审新鲜度守卫已落地（release check 核 commit 距离/评审日期，N6），但证据包本身仍过时（落后 298 commit，待重新评审）；设备证据缺
- `integration-requests/G17/borrow-public-research.yaml`（#98，open/—）：无快照映射，按交接卡保留

## 4. 复核命令

```bash
# YAML 总数（含 archive 子目录；本轮未移动/删除，故仍为 120）
find integration-requests -name '*.yaml' | wc -l
# 机读索引可解析且卡数一致
python3 -c "import json;d=json.load(open('integration-requests/index.json'));print(d['total_yaml'],d['counts'])"
# CI 格式校验（120/120 machine-readable）
python3 ci/jobs/audit/check_integration_requests.py
# 已写 closed 的 YAML
grep -rl '^status: closed' integration-requests/ | sort
# 确认未触碰 G00-04（应无本轮新增 diff；其改动归 PB 代理）
git diff -- integration-requests/G00/G00-04.yaml
```

## 5. 与既有台账关系

- `integration-requests/README.md`：人工普查与校准纪律（status 词表、去重结论），继续有效；本 INDEX 是其机读补充，不替代。
- UI v2 进度权威源：`scripts/progress_snapshot.py`（101 卡：35 LANDED/53 PARTIAL/1 SEAM/12 RETIRED）。
- 本索引只做治理标注，不修改任何代码、`Cargo.toml`、`scripts/`、`.github/workflows/`。