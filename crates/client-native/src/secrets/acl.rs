//! Windows 密钥文件 DACL 收紧（icacls）。
//!
//! 主密钥文件 `keys/secrets-file.key` 与密文 `secrets-file.json` 都走
//! [`super::write_private`]（Unix 0600 原子写）；Windows 上用户目录默认 ACL
//! 可能过宽，这里用 `icacls /inheritance:r /grant:r "<user>:F"` 去掉继承并只
//! 授予当前用户完全控制。命令构造抽成纯函数 [`windows_icacls_args`]，非
//! Windows 也能单测参数形状；真实执行只在 Windows 编译。

use std::path::Path;

#[cfg(target_os = "windows")]
use super::redact_log_text;

/// Windows 密钥文件 ACL 收紧的真实结果（供宿主记账/告警，不假装生效）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyAclResult {
    /// 非 Windows 平台：Unix 已用 0600/0700 收紧，无需 DACL 动作。
    NotApplicable,
    /// Windows icacls 退出码 0，DACL 已收紧到当前用户。
    Applied,
    /// Windows 收紧失败；`error` 已脱敏（可能内嵌用户名/路径），宿主可记账/告警。
    Failed(String),
}

/// 构造 `icacls` 参数（不含程序名）：
/// `<file> /inheritance:r /grant:r "<user>:F"`。
///
/// 抽成纯函数以便在非 Windows 上验证命令形状，避免平台相关单测。
#[must_use]
pub fn windows_icacls_args(path: &Path, user: &str) -> Vec<String> {
    vec![
        path.to_string_lossy().into_owned(),
        "/inheritance:r".to_string(),
        "/grant:r".to_string(),
        format!("{user}:F"),
    ]
}

/// Windows：执行 `icacls <file> /inheritance:r /grant:r "<user>:F"`。
#[cfg(target_os = "windows")]
pub fn apply_windows_key_acl(path: &Path) -> Result<(), String> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    if user.trim().is_empty() {
        return Err("USERNAME 环境变量为空，无法定位当前用户".to_string());
    }
    let status = std::process::Command::new("icacls")
        .args(windows_icacls_args(path, &user))
        .status()
        .map_err(|e| format!("启动 icacls 失败：{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("icacls 退出码 {status}"))
    }
}

/// 收紧密钥文件 ACL：Windows 真实执行 icacls，其它平台返回
/// [`KeyAclResult::NotApplicable`]。失败时错误文本先经脱敏再返回，绝不把
/// 用户名/路径原样塞进日志或能力状态。
pub fn harden_key_file_acl(path: &Path) -> KeyAclResult {
    #[cfg(target_os = "windows")]
    {
        match apply_windows_key_acl(path) {
            Ok(()) => KeyAclResult::Applied,
            Err(error) => KeyAclResult::Failed(redact_log_text(&error)),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        KeyAclResult::NotApplicable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icacls_args_match_expected_dacl_shape() {
        let path = Path::new(r"C:\Users\alice\AppData\secrets-file.key");
        let args = windows_icacls_args(path, "alice");
        assert_eq!(
            args,
            vec![
                r"C:\Users\alice\AppData\secrets-file.key".to_string(),
                "/inheritance:r".to_string(),
                "/grant:r".to_string(),
                "alice:F".to_string(),
            ]
        );
    }

    #[test]
    fn icacls_args_quote_user_grant_token() {
        // 用户名字符串原样拼进 grant 令牌（icacls 自身解析引号/空格）。
        let args = windows_icacls_args(Path::new("/tmp/k"), "domain\\bob");
        assert_eq!(args[3], "domain\\bob:F");
    }

    #[test]
    fn non_windows_is_not_applicable() {
        // 非 Windows 单测环境下应明确返回 NotApplicable，而不是假装 Applied。
        #[cfg(not(target_os = "windows"))]
        assert_eq!(
            harden_key_file_acl(Path::new("/tmp/whatever.key")),
            KeyAclResult::NotApplicable
        );
    }
}
