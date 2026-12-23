//! 目标 id 形状校验（原 `crate::target::check_target`）。
//!
//! 目标 id 会被拼进平台查询/命令参数；拒绝空串、超长与非 ASCII 安全字符，
//! 避免控制字符或路径分隔符进入领域命令。错误分类保持不变（422）。

use crate::error::{AdminError, Result};

/// 目标 id 的形状：平台生成的都是 hex，群/会话 id 允许 `-_`。
pub fn check_target(id: &str) -> Result<String> {
    let id = id.trim();
    if id.is_empty() || id.len() > 64 {
        return Err(AdminError::bad_input("目标 id 长度需在 1..=64"));
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(AdminError::bad_input(format!(
            "目标 id {id:?} 形状不对：只允许 ASCII 字母数字与 - _ ."
        )));
    }
    Ok(id.to_string())
}
