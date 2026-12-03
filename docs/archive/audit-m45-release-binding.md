# M-45：release manifest 绑定 artifact / 测试证据 / 签名指纹

状态：**关闭**（2026-12-01，批 115）。

审计原文要求：release manifest 绑定每个发布 artifact 的测试证据与证书指纹；
disabled target 不出现在 supported release。

## 修复

### 1. `supported_targets` 成为唯一可发布真相

`ci/jobs/release/make_release_manifest.py` 保留 `retired_targets` 供追溯，但新增
顶层 `supported_targets`：只有同时满足以下条件的 artifact 才进入该列表。

- 桌面端：更新清单里有 `url`、64 位 `sha256`、正数 `size` 和非空 `signature`；
- 移动端：`ci/jobs/policy/mobile-support.json` 的 `supported=true` 且目标在
  `release_targets` 中，证据里有 64 位签名证书 SHA-256。

`android-release` / `ios-release` 即使在 `disabled-jobs.json` 里仍有条目，也只出现在
`retired_targets`，绝不会进入 `supported_targets`。若策略声称某移动目标 supported、
但对应 release 作业仍登记退役，manifest 直接报错（两个事实源不允许互相矛盾）。

### 2. 每个 artifact 都有证据记录

新增 `artifact_evidence`，每条至少包含：

```json
{
  "target": "linux-x86_64",
  "kind": "desktop",
  "artifact": {"url": "...", "sha256": "<64-hex>", "size": 123},
  "signature": {"kind": "minisign", "present": true, "sha256": "<签名内容摘要>"},
  "test_evidence": {
    "ci_run_id": "12345",
    "commit": "<40-hex>",
    "version": "1.2.3",
    "required_checks": ["ci-gate", "security-gate"]
  }
}
```

- `ci_run_id` 默认取 `GITHUB_RUN_ID`；`--require-clean` 下缺失或非数字直接拒绝发布。
- `commit` 必须与本次 release 的 `--commit` 相同；artifact 的 `sha256` 来自更新清单，
  由 release job 在验签前重新计算并核对。
- 移动端记录 `kind=android-apk|ios-ipa`，`signature.fingerprint_sha256` 为 APK 签名证书
  或 IPA 叶证书的 SHA-256；IPA 另有 `team_id`。

### 3. IPA 校验补齐证书与 Team ID 绑定

`ci/jobs/mobile/check_ipa.py` 新增：

- `--expected-cert-sha256`：从 `codesign --extract-certificates` 导出的叶证书用
  `openssl x509 -fingerprint -sha256` 计算，和期望值逐字比对；
- `--expected-team-id`：解析 `codesign -dv --verbose=4` 的 `TeamIdentifier=`，不匹配即失败；
- 证据新增 `signer_sha256`、`team_id`，供 manifest 直接消费。

APK 侧的 `check_apk.py --expected-cert-sha256` 已有实现，证据里的 `signer_sha256` 同样
被 manifest 要求；本次没有重复改。

### 4. 清单版本与边界

`schema_version` 升到 2。旧消费者只读 `published` / `problems` 仍兼容；新的验签器
应只信 `supported_targets` 和 `artifact_evidence`。

桌面安装包的 Authenticode / Apple Developer ID 证书由各平台签名步骤验证，release
manifest 不复制第二份证书状态；这里绑定的是更新器实际信任的 minisign 签名摘要。
移动端证书指纹则是发布 APK/IPA 的签名证书本身。两类指纹都绑定到产生它的 CI run。

## 测试

`ci/jobs/tests/test_ci.py::ReleaseGateScopeTest` 新增 5 条：

- `test_manifest_binds_each_supported_artifact_to_tests_and_signature`：三个桌面目标
  全部进入 `supported_targets`，每条都有 artifact hash、签名摘要、CI run 与 commit；
- `test_manifest_rejects_a_publish_without_a_ci_run_id`：没有 CI run 不允许发布（显式清空
  `GITHUB_RUN_ID`，避免 CI 自身环境变量把缺参兜成通过）；
- `test_unsigned_or_unhashed_desktop_platform_is_not_supported`：缺签名或哈希的桌面
  平台既不通过门禁，也不进入 supported 列表；
- `test_supported_mobile_needs_a_pinned_signer_certificate`：策略声明 Android supported
  时，只有 artifact hash 的证据仍红；补上 `signer_sha256` 才变绿并进入 supported；
- `test_ipa_parser_reads_team_and_certificate_fingerprint`：`TeamIdentifier` 与
  `SHA256 Fingerprint` 解析（含冒号归一化）。

本地结果：`python3 -m unittest ci.jobs.tests.test_ci.ReleaseGateScopeTest -v` → 14 passed。

## 没做的事

- `android-release` / `ios-release` 仍是退役作业，本次不重新启用移动发布；M-45 关闭
  的是“发布清单如何绑定证据”，不是“移动端已受支持”。移动端状态仍以
  `docs/mobile-support.md` 为准。
- 未修改 `.github/workflows/*`：当前 GitHub token 没有 `workflow` scope。清单脚本与
  IPA 校验器已经能被现有 release job 调用；重新启用 iOS 发布时，在
  `ci/jobs/mobile-release/job.yml` 给 `check_ipa.py` 传
  `--expected-cert-sha256` / `--expected-team-id` 即可。
