# p3-s6-e2e-smoke — updater 矛盾处置补丁（Option 1 草案，**未应用**）

> 状态：**DRAFT / 需要主代理应用并在 CI 验证**。本目录由 Task6（p3/s6-e2e-real-smoke）
> 产出，**没有**改动 `ci/jobs/**` 或 `.github/**` 任何文件；`fix.patch` 仅为提案。
> 应用权与合并权归主代理。

## 一句话定性

0.6.0 客户端**根本没有应用内更新能力**（`app.update.check` 桥恒 `NOT_IMPLEMENTED`、
无 `tauri-plugin-updater`、无发布清单 URL、UI 按钮禁用），但 CI 仍在产出并在发布链路
强校验 updater 签名清单（`createUpdaterArtifacts:true` + `--require-signature` +
minisign 验签 + release 合并），**发布侧声称的 updater 与客户端实际能力矛盾**；且
`desktop-release` 的「require the updater signing key」步骤 fail-closed，在缺少
`TAURI_SIGNING_PRIVATE_KEY*` / `TAURI_UPDATER_PUBKEY` secret 时会直接挡住桌面发布。

## 三条可选处置（代价 / 风险）

| 方案 | 做法 | 代价 | 风险 |
| --- | --- | --- | --- |
| **Option 1（本补丁，推荐用于 0.6.0）** | 0.6.0 不做应用内更新；CI 停止产出/校验 updater 清单：override 关 `createUpdaterArtifacts`，删 desktop/desktop-release 的 manifest 与签名步骤，release 编排去掉 verify/merge 与 `--desktop-manifest`（该参数在 `make_release_manifest.py` 本就可选，缺省 `{}`）。 | 需同步改 `ci/jobs/tests/test_ci.py` 两处绑定断言、重生成 `ci/jobs/generated/` 与 `.github/workflows/`，并跑通 CI；失去「未来补 updater 时的现成流水线」。 | 补丁为 YAML 源级草案，**未在 CI 实跑**；若漏改 test/generated，发布 CI 会红（见下「应用后必做」）。 |
| **Option 2（补真 updater）** | 接入 `tauri-plugin-updater` + 客户端检查/下载/安装 UI，配置签名公钥与 `https://downloads.wxlike.dev/...` 发布源，发布 job 真正签名并上传 `latest.json`/`.sig`。 | 工作量最大：插件集成、签名密钥与公钥托管、发布源/CDN、版本兼容与回滚、桌面端真机验证；超出 0.6.0 范围冻结（签名/公证明确延后）。 | 无签名 secret 与发布源时无法落地；半成品比不做更危险（假更新提示）。 |
| **Option 3（保持现状 + 文档明说不可用）** | 不改 CI；在 `docs/release/version-tracks.md` 与发布说明写明「0.6.0 不支持应用内更新，CI 产出的 manifest/签名仅为未来预留，客户端不会消费」。 | 零 CI 改动、零回归风险；`desktop-release` 仍要求签名 secret（发布前必须配齐，否则 job 红）。 | 发布链路持续产出客户端永不消费的签名工件，存在「看起来能自动更新」的误导；secret 缺失会硬挡发布。 |

**Task6 建议**：0.6.0 范围冻结且无签名 secret/发布源，优先 **Option 1**（本补丁）；
若主代理判断发布流水线要为后续版本保留，则退而选 **Option 3**（此时**不要应用**
`fix.patch`，仅采纳文档结论）。Option 2 不在 0.6.0 内。

## fix.patch 覆盖范围（已 `git apply --check` 通过）

- `ci/jobs/desktop/tauri.release.override.json`：`createUpdaterArtifacts: true → false`。
- `ci/jobs/desktop/job.yml`：删除 PR job 的 unsigned manifest 步骤；C9 证据步骤改为
  直接列举 `bundle/` 产物（不再读 manifest）；上传 artifact 去掉 `manifest-*.json`。
- `ci/jobs/desktop-release/job.yml`：删除 fail-closed 签名密钥门禁；构建步骤去掉
  `TAURI_SIGNING_PRIVATE_KEY*` 环境变量并改名；删除 `--require-signature` manifest
  步骤与 minisign 验签步骤；上传去掉 manifest。
- `ci/jobs/release/job.yml`：删除「verify desktop signatures and merge manifests」
  步骤；release manifest 组装去掉 `--desktop-manifest`（Python 侧可选，缺省 `{}`）；
  GitHub release 资产列表去掉 `latest.json`。

## 应用后必做（补丁之外，主代理 / 后续任务完成）

1. **CI 测试同步**（`ci/jobs/tests/test_ci.py`，本补丁未改、本机不代改）：
   - `ManifestMergeTest`（约 721 行起，`test_merge_requires_signatures`）绑定
     `make_update_manifest.py --require-signature`；Option 1 后该脚本/语义若保留为
     未来预留，需调整断言或在测试中显式标记为预留；若随流水线一起下线则删除该类。
   - `test_manifest_binds_each_supported_artifact_to_tests_and_signature`（约 897 行）
     断言 release manifest 的 desktop 证据带 `signature.kind=minisign/present=true`；
     Option 1 后 desktop 无签名证据，需改为「desktop 不产出 updater 签名证据」的断言。
2. **重生成 generated**：`python3 ci/jobs/compose.py --output-dir ci/jobs/generated`
   （并按 `ci/jobs/compose.py --check-live` 提示同步 `.github/workflows/`），
   避免 `generated/` 漂移被 CI 拦截。
3. **发布编排复核**：`ci/jobs/release/job.yml` 中下载 `pattern: desktop-*` 的步骤
   （约 79–82 行）在 Option 1 后仅下载普通 bundle、不再被消费，可选择性删除；
   `ci/jobs/release/make_release_manifest.py` 第 266 行 `load(args.desktop_manifest, {})`
   已兼容缺省，但需确认下游没有强制 desktop signature 的校验。
4. **文档**：更新 `ci/jobs/README.md` 中 updater/manifest 相关描述与
   `docs/release/version-tracks.md`（0.6.0 明确「无应用内更新」）。
5. **CI 权威验证**：本机无法链接桌面 Rust/跑完整 release，应用后以 GitHub Actions
   的 `ci` 与 `release`（dry-run）为准；`desktop-release` 在无 secret 时应不再被门禁拦截。

## 回滚

```bash
git apply -R docs/patches/p3-s6-e2e-smoke/fix.patch   # 若已应用
# 或直接 git checkout -- ci/jobs/ 恢复（仅当这些文件没有其它未提交改动）
```
