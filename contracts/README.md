# contracts/ 契约目录权威层级（0.7.0 Batch D · issue #529）

本目录在 0.6.0 时期同时存在三套互不统一的契约形态（`actions/registry.yaml` 机器源、
`domains/*` 旧域契约、`mobile/ffi-binding.md` 手工文档）。Batch D 起按本文件收口：
**动作 / 错误码 / 锁策略各只有一个机器权威源**，旧域文件按显式映射表保留为语义规格或
回归 fixture，并由 `scripts/check-contract-authority.py` 守卫登记，禁止静默分叉。

> 守卫脚本：[`../scripts/check-contract-authority.py`](../scripts/check-contract-authority.py)
> （纯 Python 标准库，零编译；`python3 scripts/check-contract-authority.py` 全量检查）。
> 动作/错误码生成器：[`../scripts/gen-contract.py`](../scripts/gen-contract.py)。

---

## 1. 权威层级总览

### L0 — 唯一机器源（改这里，生成物由脚本再生成）

| 权威源 | 内容 | 消费方 / 生成物 |
| --- | --- | --- |
| [`actions/registry.yaml`](./actions/registry.yaml) | **全量动作唯一权威源**（#685 起合并原 `wxlike_cmd::CATALOG` 与桌面 bridge 两套清单，共 491 条）：`id` / `domain` / `status` / `params_schema` / `unavailable_reason`，以及按消费面区分的 `surfaces`（`bridge` / `cmd`）与 cmd 面的 `cmd:` 元数据块 | **bridge 面**：`scripts/gen-contract.py` → `apps/desktop-web/src/shell/core-contract.ts`（`@@gen:action-id`）、`ui/src-tauri/src/core_bridge/action_ids.rs`、`ui/src-tauri/src/core_bridge/support/state.rs`（能力表 + 错误码 match）；**cmd 面**：`tools/codegen/generate.py` → `tools/codegen/out/{ts,dart,swift,kotlin,actions.json}` 与 `crates/cmd/src/catalog/generated.rs`（`wxlike_cmd::CATALOG`） |
| [`error-codes.json`](./error-codes.json) | 桥错误码码表（`code` / `retriable` / `http_status` / `message_key` / `rust_variants`） | `scripts/gen-contract.py` → `core-contract.ts`（`@@gen:error-code`）、`support_state.inc`（`BridgeError::code()` match 与元数据） |
| [`lock-policy.json`](./lock-policy.json) | 桌面锁定态策略：`allow` / `deny` / `deny_prefixes` | `scripts/gen-lock-policy-ts.mjs` → `apps/desktop-web/src/generated/lock-policy.ts`；`ui/src-tauri/build.rs` 编译期同源 codegen（共享校验器 `scripts/lock-policy/validate.mjs`，可 `node scripts/check-lock-policy.mjs` 本地深校） |

**规则**：同一 action 的 `id` / `status` / `domain` / 参数权威定义只允许出现在
`actions/registry.yaml`；错误码只允许出现在 `error-codes.json`；锁策略只允许出现在
`lock-policy.json`。其它文件只能**引用**，不得另立第二套清单。

**#685 统一注册表与分面**：`registry.yaml` 是 51 条 CLI/MCP 命令（`cmd` 面，带 `cmd:`
元数据块）与 444 条桌面 bridge 动作（`bridge` 面，缺省 `surfaces` 即 bridge）的唯一合并源。
新增 CLI/MCP 命令：在 `registry.yaml` 加 `surfaces: [cmd]`（或 `[bridge, cmd]`）与 `cmd:` 块，
运行 `python3 tools/codegen/generate.py` 重新生成 `crates/cmd/src/catalog/generated.rs` 与四端绑定；
新增桌面 dispatch 动作：加 bridge 条目后运行 `python3 scripts/gen-contract.py`。
两个 `--check` 与 `scripts/check-contract-authority.py` 共同守零漂移，禁止再手写第二份动作清单。

### L1 — 版本与 Schema 机器清单

| 文件 | 角色 | 消费方 |
| --- | --- | --- |
| [`contracts/common/contract-versions.json`](./common/contract-versions.json) | 跨面契约版本配对清单（Rust 常量 ↔ codegen 锁 / schema / 组合根数据） | `tools/contract-versions/check_versions.py`（`python3 tools/contract-versions/check_versions.py`） |
| [`common/entries.schema.json`](./common/entries.schema.json) | 入口总账 schema | `ci/jobs/contract/check_contracts.py` 结构校验；`tools/contract-versions/check_versions.py` 版本配对 |
| [`common/envelope.schema.json`](./common/envelope.schema.json) | 组合根抽象信封 schema（`COMPOSITION_ENVELOPE_VERSION` 配对） | `ci/jobs/contract/check_contracts.py`；`tools/contract-versions/check_versions.py` |
| [`common/fixtures/protocol-v1.json`](./common/fixtures/protocol-v1.json) | 线协议信封回归 fixture | `crates/types/tests/contract_compat.rs`（Rust 测试只读扫描，不改 `crates/ffi` 等业务逻辑） |

### L2 — 仍被机器消费的旧域契约（显式例外，非动作权威）

| 文件 | 角色 | 消费方 |
| --- | --- | --- |
| [`domains/miniapps/mini-host.v1.json`](./domains/miniapps/mini-host.v1.json) | 小程序宿主桥 method 契约（`oneOf` 分支） | `packages/mini-sdk/scripts/generate.mjs` → `packages/mini-sdk/src/generated.js` / `generated.d.ts`（`npm run generate`） |
| [`domains/miniapps/mini-catalog.v1.json`](./domains/miniapps/mini-catalog.v1.json) | 小程序目录契约 | 同上 |
| [`domains/miniapps/mini-package.v1.json`](./domains/miniapps/mini-package.v1.json) | 小程序包体契约 | 同上 |

> 这三个文件是 `contracts/domains/` 下**唯一仍有代码生成消费方**的 JSON，属于保留的活跃
> 机器输入；它们描述小程序桥协议，不与 `registry.yaml` 的桌面 action 清单重叠。

### L3 — 历史域契约（语义规格 / 回归 fixture，非动作权威）

| 路径模式 | 角色 | 真实消费方 |
| --- | --- | --- |
| `domains/<domain>/contract.json` | 早期按域分散的契约（identity/calls/media 等） | `tools/contract-versions/check_versions.py` 的 `domain_contracts` glob：仅当声明 `/transport/request/version` 时校验 `<domain>-vN` 形态（calls/identity/media 命中；content/favorites/relations/search/security 未声明，记 NOTE 跳过）；`crates/cmd`、`crates/favorites`、`crates/ffi` 等 Rust 文档注释做语义对齐（非运行时读取） |
| `domains/<domain>/actions.yaml` | 域 action **参数/结果/传输语义**规格（commerce/discovery/media/services） | **无机器读取器**；供人审、集成请求（`integration-requests/G06/**` 等）引用。文件头已声明：`id/status` 以 `registry.yaml` 为唯一真值，本文件不另立清单 |
| `domains/<domain>/events.yaml` | 域领域事件语义规格（commerce/discovery/media/services） | **无机器读取器**；供人审与集成请求引用 |
| `domains/<domain>/fixtures/*.json` | 域回归样例（请求/响应/重放/边界） | **当前无代码读取器**；作为集成请求与人工回归证据保留。新增回归样例一律放入对应域的 `fixtures/` 目录 |

### L4 — 移动端人工契约文档

| 文件 | 角色 |
| --- | --- |
| [`mobile/ffi-binding.md`](./mobile/ffi-binding.md) | `crates/ffi` 导出面与 Kotlin/Swift 原生壳集成的人工说明；**代码导出面以 `crates/ffi/src/**` 为准** |
| [`mobile/core-config.md`](./mobile/core-config.md) | `CoreHandle.open` 的 `config_json` 字段说明 |

> FFI 导出面 ↔ 契约的自动化双向漂移守卫由 Batch D 第二阶段（D2）引入：
> `scripts/check-ffi-surface.py` + `contracts/mobile/ffi-surface.json` 机器清单。

---

## 2. 旧路径显式映射表（守卫登记册的文档镜像）

`scripts/check-contract-authority.py` 内的 `DOMAIN_RULES` 是本表的可执行版本；
**新增 / 移动 `contracts/domains/` 下任何文件，必须同时更新两处**，否则守卫报红。

| 旧路径模式 | 权威层级 | 消费方 | 动作权威源 |
| --- | --- | --- | --- |
| `contracts/domains/miniapps/*.v1.json` | L2 活跃 codegen 输入 | `packages/mini-sdk/scripts/generate.mjs` | 不适用（小程序桥协议） |
| `contracts/domains/*/contract.json` | L3 版本化域契约 | `tools/contract-versions/check_versions.py`（版本形态扫描） | `contracts/actions/registry.yaml` |
| `contracts/domains/*/actions.yaml` | L3 旧语义 action 规格 | 无（人审 / 集成请求） | `contracts/actions/registry.yaml` |
| `contracts/domains/*/events.yaml` | L3 旧域事件规格 | 无（人审 / 集成请求） | 不适用（事件非 action） |
| `contracts/domains/*/fixtures/**` | L3 回归 fixture | 无（回归证据） | 不适用 |

`contracts/domains/` 下若出现上表未覆盖的文件，`check-contract-authority.py` 会直接报红
（"未在守卫 DOMAIN_RULES 显式登记"），禁止静默分叉。

---

## 3. 防重与变更规则

1. **同一 action 禁止双源定义**：`registry.yaml` 是 `id/status/domain/params_schema` 的
   唯一机器源。旧 `actions.yaml` 只允许写 `params/result/transport/scope/idempotency` 等
   语义字段；守卫会扫描旧 `actions.yaml` 中 action 块内重声明的 registry 状态枚举
   （`implemented/stubbed/unavailable/not_implemented`），命中即报红。
2. **旧路径保留必须登记**：若旧工具链仍依赖某个旧路径（如 `packages/mini-sdk` 依赖
   `domains/miniapps/*.v1.json`），在本映射表与守卫 `DOMAIN_RULES` 中显式登记消费方；
   不得静默保留无人认领的重复定义。
3. **新增 / 修改 action 流程**：
   1. 改 `contracts/actions/registry.yaml`（新 id、合法 `status`、`params_schema`；
      非 `implemented` 必须给 `unavailable_reason.message_key`）；
   2. 运行 `python3 scripts/gen-contract.py` 重新生成桌面产物并提交；
   3. 若涉及错误码，改 `contracts/error-codes.json` 后同样重跑生成器；
   4. 若涉及锁定态，改 `contracts/lock-policy.json`（`app.capabilities` 为桌面壳内置
      元动作，已在守卫 `BUILTIN_LOCK_ACTIONS` 显式例外；其它 action 必须先入 registry）；
   5. 运行 `python3 scripts/check-contract-authority.py` 与
      `python3 scripts/gen-contract.py --check` 确认全绿。
4. **旧域语义文件与 registry 的关系**：`domains/<domain>/actions.yaml` 中的短 id
   （如 `balance.get`）按 `<domain>.<short>` 归一化后应对齐 registry 全 id；尚未入 registry
   的草稿语义条目由守卫以 NOTE 形式列出（不阻断），正式落地时补登记到 `registry.yaml`。

---

## 4. 守卫与本地验证

```sh
# 权威源 + 旧域映射 + 桌面生成物零漂移（全量）
python3 scripts/check-contract-authority.py

# 仅跳过 gen-contract 子进程漂移校验（临时根目录 / 单测场景）
python3 scripts/check-contract-authority.py --skip-generated-drift

# 动作/错误码生成器自身的 --check（桌面生成物漂移）
python3 scripts/gen-contract.py --check

# 守卫单测（纯 Python，模拟破坏必须报红）
python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v

# 既有契约版本配对与 CI contract 作业检查（回归）
python3 tools/contract-versions/check_versions.py
python3 ci/jobs/contract/check_contracts.py
```

守卫退出码：`0` 全部通过；`1` 存在 ERROR（重复 id、非法状态、未登记旧文件、
生成物漂移、README 与守卫登记不一致等）。

### CI 接入说明（contract job 调用链）

`contract` job 现有调用链为（`ci/jobs/contract/job.yml`，由 `ci/jobs/compose.py`
合成进 `.github/workflows/ci.yml`）：

1. `python3 ci/jobs/contract/check_contracts.py`
2. `python3 ci/jobs/build/check_gaps.py`
3. `python3 tools/codegen/generate.py --check`

`ci/jobs/contract/job.yml` 与 `.github/workflows/ci.yml` 由 `ci/jobs/compose.py`
统一合成，改动 job 片段后须运行 `python3 ci/jobs/compose.py --check` 与
`--check-live` 保持一致。#685 已移除过时的 `check_wire_variants.py` 步骤
（浏览器与 hub 现共用 `wxlike-wire` 单一 codec）。`scripts/check-contract-authority.py`
目前仍是可选的独立守卫，维护者可在上述链路中追加一步（建议位于第 1 步之后）：

```yaml
      - name: C4 contract authority guard (registry/error-codes/lock-policy/domain mapping/drift)
        run: python3 scripts/check-contract-authority.py
```

或在 `ci/jobs/contract/check_contracts.py` 中 `import` 本模块并调用 `main()`。
接入后需经 `python3 ci/jobs/compose.py --check` 重新合成 workflow；守卫本身不改变任何
既有 CI 判定逻辑，只提供独立可运行的退出码与精确差异输出。

---

## 5. 桌面生成物清单（gen-contract.py 输出，勿手改生成段）

- `apps/desktop-web/src/shell/core-contract.ts`：`@@gen:action-id`（`ActionId` 联合）、
  `@@gen:error-code`（`ErrorCode` 联合 + `ERROR_CODES`）。
- `ui/src-tauri/src/core_bridge/action_ids.inc`：`ALL_ACTION_IDS` 与每个 action 的
  `ACTION_*` 常量（整文件生成）。
- `ui/src-tauri/src/core_bridge/support_state.inc`：`@@gen:implemented-actions`、
  `@@gen:stubbed-actions`、`@@gen:bridge-error-code`、`@@gen:error-code-meta`。

漂移时运行 `python3 scripts/gen-contract.py`（不带 `--check`）重新生成；生成段带
"由 scripts/gen-contract.py 从单一源生成，勿手改" 头注。

---

## 6. 为什么不物理迁移 `domains/` 旧文件

`contracts/domains/<domain>/fixtures/` 已经是物理隔离的回归样例目录；`contract.json` /
`actions.yaml` / `events.yaml` 仍被 `tools/contract-versions` 版本扫描、`packages/mini-sdk`
代码生成（仅 miniapps）以及 Rust 文档注释 / 集成请求引用。Batch D 选择**显式登记 + 守卫
防分叉**而非一次性 `git mv` 迁移，以避免打断上述引用与并行批次；未来若整体迁到
`contracts/fixtures/` 或 `contracts/legacy/`，必须同步更新本文件映射表、守卫 `DOMAIN_RULES`
与所有引用方，并在同一 PR 内让守卫全绿。
