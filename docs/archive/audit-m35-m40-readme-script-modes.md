# M-35 / M-40：README 安全指导与 shell 可执行位

## M-35 README 安全指导陈旧

### 修复

`README.md` 两处与当前代码不一致的描述已改：

- 口令：由“PBKDF2-HMAC-SHA256 100_000 轮”改为“默认 Argon2id + 随机盐；历史 PBKDF2 账户首次成功登录透明升级，legacy 校验下限 600_000 轮”，与 `crates/platform/src/domain/users.rs`、`crates/platform/src/auth.rs` 对齐。
- 秘密聊天：删除“加密失败时 warn + 明文发送”的回退指导，改为 fail closed——无预密钥、预密钥耗尽、无会话或加密失败都取消发送并提示，与 `ui/src-tauri/src/app_state.rs::send_secret_text`、`crates/core/src/e2ee.rs` 一致。

### 验收

README 不再教任何“退化成明文”的路径；两条描述都能在代码里找到对应实现（上方路径）。

## M-40 shell 脚本 mode

### 根因

审计列出的 6 个部署/容器脚本以及仓库里其余 tracked `.sh` 共 26 个都是 `100644`。在 Linux 容器里 `./backup.sh` 会直接 `Permission denied`，只能靠调用方记得写 `bash script`。

### 修复

- `git update-index --chmod=+x` 把全部 26 个 tracked `.sh` 设为 `100755`；内容零改动。
- 新增 `ci/jobs/contract/check_script_modes.py`：解析 `git ls-files -s -- '*.sh'`，任何非 `100755` 即失败。
- `check_contracts.py` 末尾调用该检查，`contract` job 自动覆盖，无需改 workflow。
- 单测 `ci/jobs/tests/test_script_modes.py`：100644 判红，`--chmod=+x` 后通过。

### 证据

```
$ python3 ci/jobs/contract/check_script_modes.py
26 shell scripts are executable

$ python3 ci/jobs/contract/check_contracts.py
contract check: 0 error(s), 2 note(s)
```

## 残余风险

- Windows checkout 不保留 Unix mode，但 CI 与生产容器都在 Linux；Windows 开发机仍应通过 `bash script` 或 WSL 调用。
- README 其他历史章节（P1 之前）仍可能描述旧实现；本条只修审计点出的两处，未做全文重写。
