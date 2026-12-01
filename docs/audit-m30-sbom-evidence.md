# M-30：SBOM 必须有依赖图、license 证据与漏洞状态

审计基线：`60895e18`（`AUDIT-60895e18.md:634-638`）

## 问题

`third_party/reviews/sbom/wxlike.cdx.json` 只有组件清单：

- 1392 个 components（审计基线记录为 1451，锁文件变化后已不同）；
- 没有 `dependencies`，无法回答“谁依赖谁”；
- 每个组件都写 `licenses: [{"license":{"name":"NOASSERTION"}}]`，
  包括 lock 里本来有 license 的 npm 包；
- `sbom check` 只比较 component `bom-ref`，即使 `dependencies` 为空、
  license 全未知、漏洞状态缺失，也会 PASS。

一个只有名字和版本、没有边、没有 license、没有漏洞状态的 SBOM 不是供应链证据，
只是一份组件名单。

## 修复

### 1. 组件 license 证据

`Component` 增加 `license` 与 `license_source`，`to_dict()` 输出真实 license；
没有证据时仍写 `NOASSERTION`，绝不猜测。

| 来源 | 证据字段 | `license-source` |
|---|---|---|
| Cargo（本地 manifest） | `[package].license` | `cargo-manifest` |
| Cargo（本地 registry 源码） | crate `Cargo.toml` 的 `license` | `cargo-registry` |
| npm | package-lock v3 package `license` | `npm-lock` |
| npm（字段缺失） | 无 | `npm-lock:no-license` |
| pub | lock 无 license 字段 | `pubspec-lock:no-license-field` |
| Dockerfile / compose | 镜像引用无 license 字段 | `image-ref:no-license` |

当前 committed SBOM：**1211/1392 有已知 license**（约 87%）；剩余 181 个
是 pub、镜像或缺少 license 字段的 Cargo 包，明确标为未知，而不是填一个看起来
合理的值。

### 2. 依赖图

`dependencies` 从锁文件生成，不依赖联网或 cargo：

- Cargo：解析两份 `Cargo.lock` 的 `[[package]].dependencies`，按
  `(name, version)` 解析成 purl；版本歧义时只有唯一候选才连边，否则不猜。
- npm：解析 package-lock v3 的 `packages`，从最近 `node_modules` 作用域
  解析 `dependencies` / `optionalDependencies`，生成父包 → 子包边。
- 顶层 application 节点 `pkg:generic/wxlike` 连接 npm 根依赖；Cargo workspace
  成员通过自身 purl 保留。
- 当前 committed SBOM：**1393 个 dependency 节点、3943 条边**。

### 3. 漏洞状态

复用 `security/advisory-policy/advisories.json`（`wxlike.advisories.v1`，
21 条）做**离线**匹配：

- 按 `component` / `ecosystem` / `affected` 版本范围匹配组件；
- 命中写入顶层 `vulnerabilities`，`analysis.state = in_triage`，
  并明确写“离线公告数据集匹配；未做联网复核与可达性重判”；
- metadata 写 `wxlike:sbom:vulnerability-status=offline-advisories`、
  `vulnerability-count` 和 advisory 数据集 SHA-256；
- 当前命中 10 条（RUSTSEC 条目），没有被隐藏或降级成“无漏洞”。

这不是联网扫描，也不冒充联网扫描；在线 OSV 仍由独立安全作业负责。

### 4. `sbom check` 的新阻断

`sourceaudit sbom check` 现在同时校验：

| 代码 | 条件 |
|---|---|
| `SBOM-NO-DEPS` | 没有 `dependencies` 或为空 |
| `SBOM-DEP-REF` / `SBOM-DEP-TARGET` | 依赖图引用不存在/自身的组件 |
| `SBOM-DEP-MISSING` | 有组件不在依赖图中 |
| `SBOM-DEP-EMPTY` | 图没有任何边 |
| `SBOM-DEP-COUNT` | metadata 边数与实际不一致 |
| `SBOM-NO-LICENSE` / `SBOM-NO-LICENSE-SOURCE` | 组件缺 licenses 或来源属性 |
| `SBOM-LICENSE-EMPTY` | 全部组件都是 NOASSERTION |
| `SBOM-LICENSE-COUNT` | metadata coverage 与实际不一致 |
| `SBOM-NO-VULN-STATUS` / `SBOM-NO-VULN-LIST` | 缺漏洞状态或数组 |

CI 的 `security` 静态作业本来就会跑 `sourceaudit sbom check`；本批没有改
`.github/workflows/*`，改的是 check 的实质内容，因此下一次 `security` 就会
对空图/全 NOASSERTION/缺漏洞状态报错。

## 测试

`tools/source-audit/tests/test_sbom.py` 从 11 个用例扩到 17 个：

- `test_dependency_graph_is_emitted_from_locks`
- `test_npm_dependency_edges_are_resolved`
- `test_check_blocks_empty_dependency_graph`
- `test_check_blocks_all_noassertion`
- `test_check_blocks_missing_vulnerability_status`
- `test_offline_advisory_match_is_reported_as_in_triage`
- 原有可复现、四类来源、桌面锁、漂移、幂等用例保留；
  `test_license_evidence_is_kept_and_unknown_is_not_guessed` 明确区分
  已知 MIT 与未知 `NOASSERTION`。

```bash
cd /home/user/wxlike
PYTHONPATH=tools/source-audit python3 -m unittest tools.source-audit.tests.test_sbom
# 17 tests OK
```

## 生成与验收

```bash
cd /home/user/wxlike
PYTHONPATH=tools/source-audit python3 -m sourceaudit sbom generate --root .
PYTHONPATH=tools/source-audit python3 -m sourceaudit sbom check --root .
```

当前生成结果：1392 components、1393 dependency nodes、3943 edges、
1211/1392 license、10 条 advisory 命中、`verdict=PASS`。

边界：Cargo license 来自 workspace manifest 与本机 cargo registry 源码，
不运行 `cargo metadata`（该命令在当前 workspace 上要几十秒到数分钟）。
CI 的静态作业不安装 Rust、也没有 registry 缓存，因此只校验已提交证据的
形状与锁文件漂移，不重新推导 license。这是“证据已提交、CI 校验非空”的分工，
不是把生成责任推给 CI。
