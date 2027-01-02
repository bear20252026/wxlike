use super::super::*;

pub(crate) fn act_backup_verify<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let raw = req.params["base64"].as_str().unwrap_or_default();
    let digest = hex::encode(Sha256::digest(raw.as_bytes()));
    let path = match with_local(state, |s| Ok(s.path().map(|p| p.to_path_buf()))) {
        Ok(Some(path)) => path,
        Ok(None) => {
            return Ok(json!({ "valid": false, "reason": "本地库未打开", "digest": digest }))
        }
        Err(err) => {
            return Ok(json!({ "valid": false, "reason": err.message(), "digest": digest }))
        }
    };
    let current = match current_account_id(state, core) {
        Ok(id) => id,
        Err(err) => {
            return Ok(json!({ "valid": false, "reason": err.message(), "digest": digest }))
        }
    };
    let unpacked = match unpack_backup(&path, raw) {
        Ok(v) => v,
        Err(err) => {
            return Ok(json!({ "valid": false, "reason": err.message(), "digest": digest }))
        }
    };
    if unpacked.account_id != current {
        return Ok(json!({
            "valid": false,
            "reason": "备份属于其他账号",
            "digest": unpacked.digest,
        }));
    }
    // 信封头 schema_version 即导出时的 DB user_version：接受 [1, 当前]，
    // 高于当前版本明确判无效并给出可识别原因（不静默当成功）。
    if let Err(reason) = crate::store::check_backup_schema_version(unpacked.schema_version) {
        return Ok(json!({
            "valid": false,
            "reason": reason,
            "digest": unpacked.digest,
        }));
    }
    let tmp = path.with_extension("backup-verify.db");
    let result: Result<Value, BridgeError> = (|| {
        write_temp_backup(&tmp, &unpacked.bytes)?;
        validate_backup_db(&tmp, &current)?;
        Ok(json!({
            "valid": true,
            "digest": unpacked.digest,
            "account_id": unpacked.account_id,
            "schema_version": unpacked.schema_version,
            "size": unpacked.bytes.len(),
        }))
    })();
    let _ = std::fs::remove_file(&tmp);
    remove_sqlite_sidecars(&tmp);
    match result {
        Ok(ok) => Ok(ok),
        Err(err) => Ok(json!({ "valid": false, "reason": err.message(), "digest": digest })),
    }
}

pub(crate) fn replace_local_db_atomically(
    state: &AppState,
    path: &std::path::Path,
    tmp: &std::path::Path,
) -> Result<(), BridgeError> {
    let backup = path.with_extension("pre-import");
    let _ = std::fs::remove_file(&backup);
    remove_sqlite_sidecars(&backup);
    state.close_local();
    remove_sqlite_sidecars(path);
    if path.exists() {
        if let Err(err) = std::fs::rename(path, &backup) {
            let _ = state.reopen_local(path);
            return Err(BridgeError::Other(format!("保存旧本地库失败：{err}")));
        }
    }
    sync_parent_dir(path);
    if let Err(err) = std::fs::rename(tmp, path) {
        if backup.exists() {
            let _ = std::fs::rename(&backup, path);
        }
        let _ = state.reopen_local(path);
        return Err(BridgeError::Other(format!("替换本地库失败：{err}")));
    }
    sync_parent_dir(path);
    match state.reopen_local(path) {
        Ok(()) => {
            let _ = std::fs::remove_file(&backup);
            remove_sqlite_sidecars(&backup);
            Ok(())
        }
        Err(err) => {
            let _ = std::fs::remove_file(path);
            if backup.exists() {
                let _ = std::fs::rename(&backup, path);
            }
            let rollback = state
                .reopen_local(path)
                .map_err(|e| BridgeError::Other(format!("导入失败且回滚失败：{err}; {e}")));
            if rollback.is_ok() {
                Err(BridgeError::Other(format!("导入失败，已回滚：{err}")))
            } else {
                rollback
            }
        }
    }
}

pub(crate) fn act_backup_import<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let raw = req.params["base64"].as_str().unwrap_or_default();
    if req.params["confirmation"].as_str() != Some("IMPORT") {
        return Err(BridgeError::Confirmation(
            "导入会覆盖本地数据，需要再次确认".into(),
        ));
    }
    if outbox_pending(state) > 0 {
        return Err(BridgeError::Conflict("还有未发送消息，导入前先清空".into()));
    }
    let Some(path) = with_local(state, |s| Ok(s.path().map(|p| p.to_path_buf())))? else {
        return Err(BridgeError::Other("本地库未打开".into()));
    };
    let account_id = current_account_id(state, core)?;
    let unpacked = unpack_backup(&path, raw)?;
    if unpacked.account_id != account_id {
        return Err(BridgeError::Validation("备份属于其他账号".into()));
    }
    if let Err(reason) = crate::store::check_backup_schema_version(unpacked.schema_version) {
        return Err(BridgeError::Validation(reason));
    }
    let tmp = path.with_extension("import-tmp");
    remove_sqlite_sidecars(&tmp);
    write_temp_backup(&tmp, &unpacked.bytes)?;
    if let Err(err) = validate_backup_db(&tmp, &account_id) {
        let _ = std::fs::remove_file(&tmp);
        remove_sqlite_sidecars(&tmp);
        return Err(err);
    }
    replace_local_db_atomically(state, &path, &tmp)?;
    emit_core(app, "search.invalidated", "me", json!({}));
    Ok(json!({
        "imported": true,
        "digest": unpacked.digest,
        "account_id": unpacked.account_id,
        "schema_version": unpacked.schema_version,
    }))
}

/// app.info 载荷：版本号直接来自编译期 `CARGO_PKG_VERSION`（Cargo.toml 包版本），
/// 不硬编码；platform/arch/profile 来自编译目标与 debug 断言。
pub(crate) fn app_info_payload() -> Value {
    json!({
        "name": "wxlike",
        "version": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "build_profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "commit": option_env!("WXLIKE_GIT_SHA").unwrap_or("unknown"),
        "built_at": iso_ms(option_env!("WXLIKE_BUILD_TIME").and_then(|t| t.parse().ok()).unwrap_or(0)),
        "licenses": [
            { "name": "wxlike", "license": "AGPL-3.0-only" },
            { "name": "tauri", "license": "MIT/Apache-2.0" },
            { "name": "quinn (QUIC)", "license": "MIT/Apache-2.0" },
        ],
    })
}

pub(crate) fn act_app_info<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    Ok(app_info_payload())
}

/// `app.update.check`：当前没有桌面发布源，也没有 tauri-plugin-updater，
/// 诚实返回 NOT_IMPLEMENTED（结构化错误码），不伪造 latest/available，不做静默下载安装。
pub(crate) fn act_app_update_check<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core, req);
    // 本仓没有配置任何发布清单 URL（无 server 侧 /api/releases、无 updater 插件），
    // 因此 manifest 恒为 None；保留纯函数决策入口，未来接入发布源时只需传入清单。
    update_check_manifest_decision(env!("CARGO_PKG_VERSION"), None)
}

/// 发布清单决策（纯函数，便于 tests.inc 覆盖"有清单/无清单"两条路径）。
/// `manifest = None` 表示没有发布源：NOT_IMPLEMENTED 并写明缺什么；
/// 有清单时比对版本，返回 `{current, latest, available, download_url}`。
pub(crate) fn update_check_manifest_decision(
    current: &str,
    manifest: Option<&Value>,
) -> Result<Value, BridgeError> {
    let Some(manifest) = manifest else {
        return Err(BridgeError::NotImpl(
            "应用内更新不可用：1) 未集成 tauri-plugin-updater（Cargo.toml/Cargo.lock 均无此依赖，离线环境不允许新增 crate），无法做签名校验与静默下载安装；2) 服务端未提供桌面版本发布源（无 /api/releases 或版本清单接口）。需要集成 tauri-plugin-updater、配置更新签名公钥与发布清单端点后才能接真；当前不做任何下载或安装。".into(),
        ));
    };
    let latest = manifest["latest"].as_str().unwrap_or_default();
    let download_url = manifest["download_url"].as_str().unwrap_or_default();
    if latest.is_empty() {
        return Err(BridgeError::Other("发布清单缺少 latest 版本字段".into()));
    }
    let available = compare_semver(current, latest) == std::cmp::Ordering::Less;
    Ok(json!({
        "current": current,
        "latest": latest,
        "available": available,
        "download_url": if available { download_url } else { "" },
    }))
}

/// 极简 semver 比较：按 `.`/`-`/`+` 分段取前导数字比较，非数字段按 0 处理（无新依赖）。
pub(crate) fn compare_semver(a: &str, b: &str) -> std::cmp::Ordering {
    fn parts(v: &str) -> Vec<u64> {
        v.split(['.', '-', '+'])
            .filter_map(|seg| {
                seg.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse()
                    .ok()
            })
            .collect()
    }
    let pa = parts(a);
    let pb = parts(b);
    for i in 0..pa.len().max(pb.len()) {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        if x != y {
            return x.cmp(&y);
        }
    }
    std::cmp::Ordering::Equal
}

// ---------------------------------------------------------------------------
// 钱包（#293）：认证传输 + 域处理器
//
// 这七条 action 是"核心是唯一会话归属地"的第一块竖切：React 侧的钱包/商务页
// 过去直接 `fetch(baseUrl() + "/api/wallet/…")`，而 `setBaseUrl`/`saveSession`
// 没有任何调用点，所以那些请求**根本没带凭据**（#293 的缺陷本体）。改由桥代持
// 会话之后，webview 不再发 HTTP，token 也不出 Rust。
// ---------------------------------------------------------------------------
