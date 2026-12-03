# M-41：Codegen / source-audit 覆盖缺口

基线：`60895e18`。本批对应审计 M-41（Codegen/source-audit 覆盖缺口）。
目标不是改命令语义，而是把“少扫一份锁、少一条装配、跳过一个动态路由”从
静默通过改为阻断。

## 发现的真实缺口

1. **codegen 只比条数，不比装配项。** `generate.py` 从域文件扫 `spec(...)`，
   再拿 `mod.rs` 的 `CATALOG` 只比 `len()`；数量相同但换一条命令会通过。
   生成物顺序也按域文件字母序，而 `contract_v1_baseline.rs` 明确
   “catalog 顺序也是输出顺序”。实际 `actions.json` 第一条是
   `channel.roles`，基线第一条是 `conv.list`。
2. **依赖锁清单有陈旧/遗漏项。** `inventory.py` 登记了已随 C-02 退役的
   `ui/package-lock.json`、`design/ui-v2/package-lock.json`，两份都不存在；
   同时产品包 `packages/mini-sdk/package-lock.json` 没有登记。SBOM 与
   advisories 对缺失锁都是 `if not is_file(): continue`，因此两边都静默少扫。
3. **授权矩阵扫描会跳过动态路径。** `scan_routes()` 对没有字符串字面量的
   `.route(...)` 直接 `continue`；矩阵与源码的“三方核对”会少一条端点。
   矩阵/源码重复 `(method,path)` 也会在 `dict` 里互相覆盖。

## 本批落点

### codegen：以 `CATALOG` 装配为唯一真值

- `tools/codegen/generate.py`
  - 每条命令必须声明为 `pub(super) const NAME: CommandSpec = spec(...)` 或
    `read_no_args(...)`；匿名 `spec(...)` 直接报错。
  - 检查命令 id 全局唯一、常量引用唯一。
  - `_reconcile_with_assembly()` 解析 `mod.rs` 的 `CATALOG`，按
    `域::常量` 逐项对账：域文件有、装配没有；装配有、域文件没有；重复装配
    都报错。
  - 生成顺序改为 `CATALOG` 装配顺序；CLI 帮助、`tools/list` 与生成物同序。
- 重新生成 6 个产物：`actions.json`、TS/Dart/Swift/Kotlin 契约、`manifest.json`。
  命令数仍为 **50**，参数数仍为 **89**，没有新增/删除命令。

### source-audit：锁扫描面穷举 + 缺锁阻断

- `tools/source-audit/sourceaudit/inventory.py`
  - 新增 `PUBSPEC_LOCKS`、`registered_locks()`、`discover_locks()`、`validate()`。
  - `validate()` 同时阻断：登记的锁不存在；仓库里发现未登记的产品锁。
  - 移除退役的 `ui/package-lock.json`、`design/ui-v2/package-lock.json`；
    新增 `packages/mini-sdk/package-lock.json`（surface=`mini-sdk`）。
  - `tests/security/Cargo.lock` 显式豁免：独立安全回归 workspace，不随产品分发；
    不是“碰巧没扫到”。
- `sbom.collect()` 与 `advisories.check()` 入口调用 `validate()`；缺锁/漏登记
  不再生成一个“看起来完整”的 SBOM 或漏洞报告。
- 重新生成 `third_party/reviews/sbom/wxlike.cdx.json`；组件数 **1392** 不变
  （mini-sdk 的 TypeScript 与其它锁去重），但扫描来源已覆盖 mini-sdk。

### authz：动态路径不再静默跳过

- `scan_routes()` 遇到非字面量路径抛 `DataError`；扫到 0 条路由也报错。
- `check()` 增加 `AUTHZ-DUPLICATE`：矩阵或源码的 `(method,path)` 重复即阻断。
- 当前真实仓库：**252** 条源码路由 / **252** 行矩阵，`authz check` 通过。

## 测试

```text
PYTHONPATH=tools/source-audit python3 -m unittest discover -s tools/source-audit/tests
  122 passed

python3 -m unittest ci/jobs/tests/test_codegen_emitters.py -v
  16 passed
```

新增/更新的关键断言：

- `test_catalog_order_matches_contract_baseline`：生成物 id 顺序必须等于
  `contract_v1_baseline.rs` 的 `BASELINE_IDS`。
- `test_catalog_assembly_has_no_duplicate_refs`：`CATALOG` 不允许重复常量引用。
- `test_new_product_lock_must_be_registered` / `test_missing_registered_lock_blocks`：
  新锁不登记、登记锁缺失都必须是 `DataError`。
- `test_independent_security_workspace_is_exempt`：安全测试 workspace 只按
  显式豁免排除。
- `test_dynamic_route_path_is_rejected`：动态路由路径不得被静默跳过。

## 边界

- 本批只改 codegen 顺序与扫描覆盖，不改命令行为、schema 字段或权限判定。
- `actions.json` 的顺序变化是契约校正：与 `CATALOG`、`BASELINE_IDS` 对齐；
  消费方按 id 查找，不依赖旧字母序。
- 没有把 `tests/security/Cargo.lock` 纳入产品 SBOM；它是独立回归工程，
  豁免原因写在 `inventory.py`，不是遗漏。
- 旧 `ui/package-lock.json` 与 `design/ui-v2/package-lock.json` 的删除依据是
  `docs/archive/audit-c02-old-ui-retirement.md` 与 `ci/jobs/README.md` 的退役记录；
  本批不恢复旧 UI。
