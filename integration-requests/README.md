# integration-requests/ 台账与去重校准（2026-12-03）

> 本文件是 `integration-requests/` 的**人工台账**，不是机器校验器。
> 机器格式门禁是 `ci/jobs/audit/check_integration_requests.py`（CI audit job 调用）：
> 只校验每个 yaml 可解析、顶层为 mapping、含身份键（`task` / `issue` / `task_issue` /
> `request_id` / `card` / `group_issue` 之一），**不校验 status 取值，也不做去重**。
> 本台账记录普查结论、同请求文件簇的保留决定、status 词表与校准纪律。
>
> 纪律：**未完成的请求一律保留，不得为了"收敛"而关单；没有关闭证据不得自造 `status: closed`。**

## 1. 库存快照（2026-12-03 普查）

- 18 个组目录：`G00/` … `G17/`（任务口述"19 个目录"含本根目录自身）。
- **120 个 YAML**（`*.yaml` / `*.yml`），另有根目录 `DELIVERY-2026-10-24-borrow-inputs.md`
  （GitHub 评论投递留档，非请求单）。
- 109 个不同身份键；**0 个字节级重复文件**（md5 两两不同）。
- 22 个 yaml 带自由文本 `status`；**98 个无 `status` 字段**（校验器不要求）。
- 全仓 **0 个字面 `status: closed`**：当前没有任何一份请求具备"已合并 + 验收 + CI 证据"
  的关闭依据，因此本轮**关闭 0 单、物理合并 0 份、删除 0 份**。

## 2. 去重方法与结论

普查口径：

1. **字节级**：对 120 个 yaml 算 md5，0 组完全相同 → 不存在可直接删除的复制件。
2. **身份键**：按 `task_issue / issue / task / request_id / card / group_issue` 归组，
   得到 9 组"同一身份键多文件"（见 §3）。
3. **内容相似度**：同组文件正文相似度仅约 0.02–0.13，差异是**代际/角色互补**，不是重复：
   - 组卡 `Gxx/Gxx-01.yaml`：请求主体、验收与路由；
   - 编号 handoff `Gxx/123-*.yaml`、`Gxx/103-*.yaml`：对应具体 issue 的详细交接/裁决；
   - 借用输入 `Gxx/*-reference.yaml`、`scenario-acceptance.yaml`、`mars-backoff-calibration.yaml`：
     外部参照、场景验收、参数校准等输入材料（来源见根目录 `DELIVERY-2026-10-24-borrow-inputs.md`）。

**结论：不做物理合并。** 这些文件被 CI 分类策略（`ci/jobs/policy/paths.json` 的
`integration-requests/**`）、`ci/jobs/tests/test_ci.py` 的分类样例（`G17/G17-05.yaml`）、
`ci/jobs/policy/known-gaps.json`（G14 文案）与 audit job 校验器引用；合并/删除前必须先确认
无校验和、无路由、无测试断言依赖，当前证据不支持任何安全删除。保留全部 120 份。

## 3. 同请求互补文件簇（保留，不合并）

| 身份键 / 同请求簇 | 文件 | 角色与保留理由 |
| --- | --- | --- |
| `task_issue=122` | `G04/122-chat-migration-backup-flip.yaml`、`G04/G04-04.yaml` | 编号 handoff + G04-04 组卡，互补 |
| `task_issue=123` | `G03/G03-04.yaml`、`G03/mars-backoff-calibration.yaml` | 组卡 + Mars 退避参数校准输入 |
| `task_issue=127` | `G06/G06-01-ledger-append-only-ddl.yaml`、`G06/G06-01.yaml` | DDL 细节 + G06-01 主卡 |
| `task_issue=130`（3 份） | `G06/G06-02-payment-refresh.yaml`、`G06/G06-02-provider-callback.yaml`、`G06/G06-02.yaml` | 退款链 / 供应商回调 / 主卡三视角 |
| `task_issue=134` | `G06/G06-04.yaml`、`G06/scenario-acceptance.yaml` | 主卡 + 场景验收输入 |
| `task_issue=153`（3 份） | `G09/G09-02.yaml`、`G09/G09-06.yaml`、`G09/trtc-signaling-reference.yaml` | 两张卡 + TRTC 信令参照输入 |
| `task_issue=176` | `G14/176-admin-authn-order.yaml`、`G14/G14-01.yaml` | admin 鉴权顺序 handoff + G14-01 主卡 |
| `issue=.../143` | `G07/143-service-order-store.yaml`、`G07/G07-04.yaml` | 服务订单存储 handoff + 组卡 |
| `issue=.../193` | `G17/G17-01.yaml`、`G17/G17-06-rusqlite-sqlite3-migration.yaml` | 主卡 + rusqlite/sqlite3 迁移细节 |

另有 G02 三对**同 issue 但身份键字段写法不同**的互补簇（`G02-01`↔`103-identity-audience-fail-closed`、
`G02-02`↔`108-relations-fail-closed`、`G02-05`↔`114-prefs-surface-status`）：组卡用
`issue` URL + `task`，编号 handoff 同时写 `task_issue`/`issue`/`request_id`/`card`。
二者描述同一请求的不同代际，**一并保留**，后续若统一身份键写法需同步改校验器与测试。

> 说明：`G08/G08-01..05.yaml` 与 `G16/G16-01..05.yaml` 是 10 张**不同卡片**（各自 `task`/`card`），
> 不是重复文件，勿因同目录多文件而合并。

## 4. status 词表与校准纪律

`status` 是**自由文本**（校验器不枚举），当前 22 份取值分布：

| 数量 | status 原文（归一化） | 含义 / 处置 |
| --- | --- | --- |
| 98 | （无 `status` 字段） | 未标注；不擅自补写 |
| 7 | `executed-pending-live-evidence` | 代码已执行，**待真机/线上证据**，保持 open |
| 6 | `requested`（`G13/G13-01..06.yaml`） | 已请求未执行，保持 open |
| 2 | `待本 PR 合并后执行（合并权在所有者）`（G02/103、108） | 等 PR 合并，保持 open |
| 2 | `executed-pending-pg-migration`（G06-01-ledger、G06-02-provider-callback） | 待 PG 迁移，保持 open |
| 1 | `UNBLOCKED_READY`（`G00/G00-04.yaml`） | 已解锁可开工，但 **S2–S6 未完成**，G00-04-PG 仍 open |
| 1 | `信息同步为主，无需 G00 动作；账本行保持 blocked`（G02/114） | 明确保持 blocked |
| 1 | `HTTP 面已接线…只剩平台/真机证据`（G02-01） | 待证据，保持 open |
| 1 | `部分接线…发现面过滤待 G05`（G02-02） | 部分完成，保持 open |
| 1 | `四面 HTTP 面已接线并绿…三项由 G00 执行后才可验收`（G02-05） | 待 G00 与验收，保持 open |

**校准规则（后续维护者遵守）：**

1. **不自造状态值**：yaml 已有 `status` 字段就沿用其自由文本口径；没有就不补。
2. **关闭必须有证据**：仅当对应 PR 已合并、验收项（含真机/PG/CI 证据）齐备、且无未完成
   子项时，才把 `status` 改为明确的关闭值（如 `closed`），并在 `progress`/`resolution`
   留痕；**不得为了台账好看批量关闭 PARTIAL / pending / requested**。
3. **未完成一律保留**：`G00-04-PG`（`G00/G00-04.yaml`，`UNBLOCKED_READY`，剩余
   S2 PG profile/repo、S3 数据导入与影子读、S4 回退快照、S5 restore drill、S6 PG 版本裁决）、
   `G13-01..06`（requested）、`G06` 系列（pending-live-evidence / pending-pg-migration）、
   `G02` 系列（待证据 / 待 G05 / 待 G00）等全部保持 open。
4. **合并/删除前先查引用**：`grep -rn "<文件名或 request_id>"` 全仓，确认
   `ci/jobs/`（校验器、`paths.json`、`known-gaps.json`、测试）、`docs/`、`README` 与
   集成脚本无依赖；`check_delivery_checksums.py` 当前不覆盖本目录，但不代表未来不加。
5. 新增 yaml 必须能通过 `python3 ci/jobs/audit/check_integration_requests.py`（或 CI audit job）。

## 5. 与其他台账的关系

- UI v2 卡片进度以 `scripts/progress_snapshot.py` 为单一权威源（101 卡：35 LANDED /
  53 PARTIAL / 1 SEAM / 12 RETIRED），**不要**用本目录 yaml 的 status 反推 UI 完成度。
- 存储 / PG 边界见 `docs/architecture-boundaries.md` §1、§4；G00-04 的技术台账见
  `docs/g00-04-storage-port.md` 与 `docs/g00-04-s3-m019-m022-pg-coverage.md`。
- 本 README 只做人工收敛与校准说明，不替代任何 yaml 内的 `progress` / `plan_after_unblock`。
