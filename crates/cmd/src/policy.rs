//! **权限控制中心**：所有"这个 agent 能不能做这件事"的判断只在这里做一次。
//!
//! 借 WordCraft 的能力模型（`--automation-read-root` / `--automation-write-root`），
//! 但把"路径"换成"会话"：IM 的边界是**哪些会话**、**能不能写**、**能不能做破坏性操作**。
//!
//! 三条设计约束：
//! 1. **不写在 handler 里**——命令实现只负责做事，不做权限判断；
//! 2. **默认拒绝**——没有显式授予的会话/能力一律不行；
//! 3. **拒绝要可读**——错误消息里带具体会话 id 和"该开哪个开关"，
//!    agent 读到后能自己纠正（WordCraft 的 `automation path rejected: ...` 同款）。

use crate::{get, Capability, CommandSpec};
use std::fmt;

/// 拒绝原因。每条都带足够的信息让调用方自己修。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deny {
    /// 命令 id 不存在（拼错或版本不匹配）。
    UnknownCommand(String),
    /// 会话不在白名单里。
    ConvNotAllowed { conv: String, reason: &'static str },
    /// 会话类命令没给 conv 参数。
    MissingConv(String),
    /// 只读模式：拒绝一切写。
    ReadOnly(String),
    /// 没开写权限。
    WriteDisabled(String),
    /// 没开破坏性权限。
    DestructiveDisabled(String),
}

impl fmt::Display for Deny {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Deny::UnknownCommand(id) => write!(f, "unknown command {id:?} (call im_list_commands)"),
            Deny::ConvNotAllowed { conv, reason } => write!(
                f,
                "conversation {conv} is not allowed: {reason} (grant it with --allow-conv)"
            ),
            Deny::MissingConv(id) => {
                write!(f, "{id} needs a `conv` param, but none was given")
            }
            Deny::ReadOnly(id) => write!(
                f,
                "{id} is a write command and this session is read-only (drop --read-only)"
            ),
            Deny::WriteDisabled(id) => write!(
                f,
                "{id} writes and write access was not granted (add --allow-write)"
            ),
            Deny::DestructiveDisabled(id) => write!(
                f,
                "{id} is destructive and destructive access was not granted (add --allow-destructive)"
            ),
        }
    }
}

impl std::error::Error for Deny {}

impl Deny {
    /// 机器可读的拒绝码，用途与 [`crate::auth::AuthError::code`] 同一条：
    /// 文案会改，码不能改。
    pub fn code(&self) -> &'static str {
        match self {
            Deny::UnknownCommand(_) => "unknown_command",
            Deny::ConvNotAllowed { .. } => "conv_not_allowed",
            Deny::MissingConv(_) => "missing_conv",
            Deny::ReadOnly(_) => "read_only",
            Deny::WriteDisabled(_) => "write_disabled",
            Deny::DestructiveDisabled(_) => "destructive_disabled",
        }
    }
}

/// 一个 agent 会话被授予的能力边界。
#[derive(Clone, Debug, Default)]
pub struct Policy {
    /// 允许的会话，支持 `*` 通配（`d-*~alice` 表示"我和任何人的直聊"）。
    /// **空 = 一个都不许**，与 WordCraft 的"不给 root 就没有访问"一致。
    allow_conv: Vec<String>,
    /// 是否允许写命令。
    allow_write: bool,
    /// 是否允许破坏性命令（踢人、撤回他人消息）。默认 false。
    allow_destructive: bool,
}

impl Policy {
    /// 只读、零会话：最保守的起点。
    pub fn none() -> Self {
        Self::default()
    }

    /// 显式构造。`convs` 里的空串会被忽略（防止误传 `""` 当成"全部"）。
    pub fn new<I, S>(convs: I, allow_write: bool, allow_destructive: bool) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            allow_conv: convs
                .into_iter()
                .map(Into::into)
                .filter(|c| !c.trim().is_empty())
                .collect(),
            allow_write,
            allow_destructive,
        }
    }

    /// 从环境变量读（`WXLIKE_AGENT_ALLOW_CONV` 用逗号分隔）。
    ///
    /// 为什么支持环境变量：容器/systemd 里传 flag 麻烦，而 MCP 客户端配置里
    /// 写 `env` 更自然。两条路通向同一个 Policy。
    pub fn from_env() -> Self {
        let convs = std::env::var("WXLIKE_AGENT_ALLOW_CONV")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .collect::<Vec<_>>();
        Self::new(
            convs,
            env_flag("WXLIKE_AGENT_ALLOW_WRITE"),
            env_flag("WXLIKE_AGENT_ALLOW_DESTRUCTIVE"),
        )
    }

    /// 追加会话模式（命令行 `--allow-conv` 用）。空串照旧被忽略。
    pub fn extend_convs<I, S>(&mut self, extra: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for c in extra {
            let c = c.into();
            if !c.trim().is_empty() {
                self.allow_conv.push(c);
            }
        }
    }

    /// 开写权限。幂等：重复调用不会变成别的状态。
    pub fn grant_write(&mut self) {
        self.allow_write = true;
    }

    /// 开破坏性权限。**必然同时开写**——"能踢人不能发言"是配置错误，
    /// 让这条不变式在类型方法里成立，而不是指望每个调用方都记得。
    pub fn grant_destructive(&mut self) {
        self.allow_write = true;
        self.allow_destructive = true;
    }

    /// 压回只读（`--read-only`）：命令行比环境变量更严时以命令行为准。
    pub fn force_read_only(&mut self) {
        self.allow_write = false;
        self.allow_destructive = false;
    }

    pub fn allow_write(&self) -> bool {
        self.allow_write
    }

    pub fn allow_destructive(&self) -> bool {
        self.allow_destructive
    }

    pub fn conv_patterns(&self) -> &[String] {
        &self.allow_conv
    }

    /// 这个会话是否在白名单里。
    ///
    /// 候选会话 id 先过严格分段校验（[`is_safe_id_candidate`]），再做 glob
    /// 匹配：`g-1/../../blocks/victim` 这类路径穿越输入即使命中 `g-*`
    /// 模式也一律拒绝。校验不依赖调用方预先清洗——client/CLI/MCP 任何入口
    /// 直接把参数传进来都安全。
    pub fn conv_allowed(&self, conv: &str) -> bool {
        if !is_safe_id_candidate(conv) {
            return false;
        }
        self.allow_conv.iter().any(|p| glob_match(p, conv))
    }

    /// **唯一的授权入口**：查命令 → 查能力等级 → 查会话。
    ///
    /// 顺序是刻意的：先报"命令不存在"再报"没权限"，避免用错误消息探测命令表。
    pub fn authorize(
        &self,
        id: &str,
        params: &serde_json::Value,
    ) -> Result<&'static CommandSpec, Deny> {
        let spec = get(id).ok_or_else(|| Deny::UnknownCommand(id.to_string()))?;
        self.check_capability(spec)?;
        if spec.needs_conv {
            self.check_convs(id, params)?;
        }
        Ok(spec)
    }

    /// 需要会话的命令：至少给一个会话，且每个都在白名单内。
    fn check_convs(&self, id: &str, params: &serde_json::Value) -> Result<(), Deny> {
        let convs = convs_in(params);
        if convs.is_empty() {
            return Err(Deny::MissingConv(id.to_string()));
        }
        for conv in convs {
            if !self.conv_allowed(conv) {
                return Err(Deny::ConvNotAllowed {
                    conv: conv.to_string(),
                    reason: "outside the allowlist",
                });
            }
        }
        Ok(())
    }

    fn check_capability(&self, spec: &CommandSpec) -> Result<(), Deny> {
        match spec.capability {
            Capability::Read => Ok(()),
            Capability::Write => {
                if !self.allow_write {
                    return Err(Deny::WriteDisabled(spec.id.to_string()));
                }
                Ok(())
            }
            Capability::Destructive => {
                if !self.allow_destructive {
                    return Err(Deny::DestructiveDisabled(spec.id.to_string()));
                }
                // 破坏性命令必然也是写；只开破坏性不开写是配置错误，
                // 按"写也没开"处理，避免出现"能踢人但不能发消息"的怪状态。
                if !self.allow_write {
                    return Err(Deny::ReadOnly(spec.id.to_string()));
                }
                Ok(())
            }
        }
    }

    /// 列会话时用：把结果过滤到白名单内（`conv.list` 不该泄露白名单外的会话）。
    pub fn retain_allowed(&self, convs: &mut Vec<String>) {
        convs.retain(|c| self.conv_allowed(c));
    }
}

fn env_flag(key: &str) -> bool {
    matches!(
        std::env::var(key).unwrap_or_default().trim(),
        "1" | "true" | "TRUE" | "yes" | "on"
    )
}

/// 从参数里取所有需要校验的会话 id。
///
/// `msg.forward` 同时涉及两个会话（来源与目标），两个都要在名单里——
/// 否则 agent 可以把一个白名单会话的内容转到名单外。
fn convs_in(params: &serde_json::Value) -> Vec<&str> {
    let mut out = Vec::new();
    for key in ["conv", "to_conv", "from_conv"] {
        if let Some(v) = params.get(key).and_then(|v| v.as_str()) {
            if !v.is_empty() {
                out.push(v);
            }
        }
    }
    out
}

/// 会话/资源 id 是**标识符**而不是文件路径：glob/白名单匹配之前必须先过
/// 这道严格校验，挡住 `g-1/../../blocks/victim` 借 `g-*` 白名单穿越，以及
/// `%2e%2e`、`%2f`、双重编码（`%252e%252e`）、反斜杠、绝对路径、控制字符
/// 等变形。fail-closed：任何拿不准的形态（非法百分号序列、残留 `%`、
/// 空段、`..`、盘符）都返回 `false`，由调用方按"不匹配/拒绝"处理。
///
/// 合法的 IM 会话 id（`g-1`、`d-bob~alice`、`d-*~alice` 模式侧不经过这里）
/// 只含字母数字与 `- _ ~ : @ .`，不含路径分隔符，因此拒绝 `/`、`\` 不会
/// 误伤真实 id。
pub(crate) fn is_safe_id_candidate(raw: &str) -> bool {
    if raw.is_empty() {
        return false;
    }
    // 先解码百分号编码（最多 4 轮，覆盖双重/三重编码），再对解码结果校验，
    // 这样 `..%2f`、`%2e%2e%2f`、`%252e%252e%252f` 都逃不掉。
    let decoded = match decode_percent_deep(raw, 4) {
        Some(decoded) => decoded,
        None => return false,
    };
    // 解码后仍残留 `%`：非法/过度嵌套的编码，合法 id 不含 `%`，拒绝。
    if decoded.contains('%') {
        return false;
    }
    // 控制字符（含 `%00` 解出的 NUL、换行、制表符）一律拒绝。
    if decoded.chars().any(char::is_control) {
        return false;
    }
    // 路径分隔符：Unix `/` 与 Windows `\` 都不允许出现在会话/资源 id 里。
    if decoded.contains('/') || decoded.contains('\\') {
        return false;
    }
    // 任何 `..` 片段（含 `foo..bar` 这类子串形态）都按穿越拒绝。
    if decoded.contains("..") {
        return false;
    }
    // Windows 盘符 `C:` / `c:`（无分隔符的绝对路径形态）。
    let bytes = decoded.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return false;
    }
    true
}

/// 反复做百分号解码直到没有 `%` 或达到 `max_rounds`。
///
/// 每轮解码都严格校验 `%` 后必须跟两位十六进制，且解码结果必须是合法
/// UTF-8；任一不满足返回 `None`（调用方 fail-closed）。解码只缩短字符串，
/// 不会无限循环。
fn decode_percent_deep(input: &str, max_rounds: usize) -> Option<String> {
    let mut current = input.to_string();
    for _ in 0..max_rounds {
        if !current.contains('%') {
            return Some(current);
        }
        let bytes = current.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
        let mut i = 0;
        let mut changed = false;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                if i + 2 >= bytes.len()
                    || !bytes[i + 1].is_ascii_hexdigit()
                    || !bytes[i + 2].is_ascii_hexdigit()
                {
                    return None;
                }
                let hex = match std::str::from_utf8(&bytes[i + 1..i + 3]) {
                    Ok(hex) => hex,
                    Err(_) => return None,
                };
                let byte = match u8::from_str_radix(hex, 16) {
                    Ok(byte) => byte,
                    Err(_) => return None,
                };
                out.push(byte);
                i += 3;
                changed = true;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        current = match String::from_utf8(out) {
            Ok(decoded) => decoded,
            Err(_) => return None,
        };
        if !changed {
            return Some(current);
        }
    }
    Some(current)
}

/// 只支持 `*` 的简单通配：够用，且可预测（不做正则，避免灾难性回溯）。
///
/// `*` 匹配任意字符序列；其余字符按字面比较，大小写敏感（会话 id 区分大小写）。
///
/// 匹配前先做严格分段校验（[`is_safe_id_candidate`]）：即使模式是 `*` 或
/// `g-*`，`g-1/../../blocks/victim` 这类穿越输入也直接返回 `false`，
/// 不依赖调用方预先清洗。
pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    if !is_safe_id_candidate(text) {
        return false;
    }
    if pattern == "*" {
        return true;
    }
    if !pattern.contains('*') {
        return pattern == text;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = text;
    // 首段必须在前缀处
    if let Some(first) = parts.first() {
        if !first.is_empty() {
            match rest.strip_prefix(first) {
                Some(r) => rest = r,
                None => return false,
            }
        }
    }
    // 末段必须在 `rest` 的后缀处；先从 rest 里剥掉，再让中间段扫描。
    // 不剥会在 `a*b*bc` vs `abc` 这类模式里让中间段重复吃掉末段。
    let last = parts.last().copied().unwrap_or("");
    if !last.is_empty() {
        let Some(stripped) = rest.strip_suffix(last) else {
            return false;
        };
        rest = stripped;
    }
    // 中间段按顺序找
    for part in parts.iter().skip(1).take(parts.len().saturating_sub(2)) {
        if part.is_empty() {
            continue;
        }
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    true
}

/// 把当前策略渲染成给人看的表格。
///
/// **两个二进制共用这一份**（`wxlike-cli policy` 与 `wxlike-cmd policy`）：
/// 以前各写一遍，文案已经漂移（一处内联 `if/else`，一处用 `yes_no()`）。
/// 返回 `String` 而不是直接 `println!`，是为了能写快照测试。
pub fn render(p: &Policy) -> String {
    let mut out = String::new();
    out.push_str("权限控制中心 · 当前生效策略\n");
    let convs = p.conv_patterns();
    out.push_str(&format!(
        "  会话白名单   {}\n",
        if convs.is_empty() {
            "（空 = 任何会话都不允许）".to_string()
        } else {
            convs.join(", ")
        }
    ));
    out.push_str(&format!("  写权限       {}\n", yes_no(p.allow_write())));
    out.push_str(&format!(
        "  破坏性权限   {}\n",
        yes_no(p.allow_destructive())
    ));
    out.push('\n');
    out.push_str(&format!("{:<20} {:<12} 判定\n", "ID", "能力"));

    let mut allowed = 0usize;
    for spec in crate::CATALOG {
        // 用一个占位会话试权限：只关心"这条命令在当前策略下能不能过"。
        // 三个键都给：`msg.forward` 要同时校验 from/to 两个会话。
        let probe = serde_json::json!({
            "conv": probe_conv(p),
            "to_conv": probe_conv(p),
            "from_conv": probe_conv(p),
        });
        match p.authorize(spec.id, &probe) {
            Ok(_) => {
                allowed += 1;
                out.push_str(&format!("{:<20} {:<12} 允许\n", spec.id, spec.capability));
            }
            Err(err) => out.push_str(&format!(
                "{:<20} {:<12} 拒绝 — {err}\n",
                spec.id, spec.capability
            )),
        }
    }
    out.push_str(&format!(
        "\n可执行 {allowed} / {} 条\n",
        crate::CATALOG.len()
    ));
    out
}

/// 拿白名单里的第一个模式当探针；没有白名单就随便给一个必然被拒的 id。
fn probe_conv(p: &Policy) -> String {
    match p.conv_patterns().first() {
        Some(pat) if !pat.contains('*') => pat.clone(),
        Some(pat) => pat.replace('*', "probe"),
        None => "probe".to_string(),
    }
}

fn yes_no(v: bool) -> &'static str {
    if v {
        "开"
    } else {
        "关"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_policy_denies_everything_conversation_scoped() {
        let p = Policy::none();
        let err = p
            .authorize("conv.unread", &json!({"conv": "d-a~b"}))
            .unwrap_err();
        assert!(matches!(err, Deny::ConvNotAllowed { .. }), "{err:?}");
        assert!(err.to_string().contains("d-a~b"), "错误里要带会话 id");
        assert!(err.to_string().contains("--allow-conv"), "要告诉人怎么修");
    }

    #[test]
    fn non_conversation_commands_work_in_read_only_mode() {
        let p = Policy::none();
        assert!(p.authorize("me.info", &json!({})).is_ok());
        assert!(p.authorize("conv.list", &json!({})).is_ok());
    }

    #[test]
    fn write_needs_the_write_flag() {
        let p = Policy::new(["g-1"], false, false);
        let err = p
            .authorize("msg.send", &json!({"conv": "g-1", "text": "hi"}))
            .unwrap_err();
        assert!(matches!(err, Deny::WriteDisabled(_)), "{err:?}");
        assert!(err.to_string().contains("--allow-write"));

        let p = Policy::new(["g-1"], true, false);
        assert!(p
            .authorize("msg.send", &json!({"conv": "g-1", "text": "hi"}))
            .is_ok());
    }

    #[test]
    fn destructive_needs_its_own_flag() {
        let p = Policy::new(["g-1"], true, false);
        let err = p
            .authorize("group.kick", &json!({"conv": "g-1", "user_id": "u2"}))
            .unwrap_err();
        assert!(matches!(err, Deny::DestructiveDisabled(_)), "{err:?}");
        assert!(err.to_string().contains("--allow-destructive"));

        let p = Policy::new(["g-1"], true, true);
        assert!(p
            .authorize("group.kick", &json!({"conv": "g-1", "user_id": "u2"}))
            .is_ok());
    }

    /// 只开破坏性、不开写：这是配置错误，不该变成"能踢人不能发言"。
    #[test]
    fn destructive_without_write_is_refused() {
        let p = Policy::new(["g-1"], false, true);
        let err = p
            .authorize("group.kick", &json!({"conv": "g-1", "user_id": "u2"}))
            .unwrap_err();
        assert!(matches!(err, Deny::ReadOnly(_)), "{err:?}");
    }

    #[test]
    fn forward_checks_both_conversations() {
        let p = Policy::new(["g-in"], true, false);
        let err = p
            .authorize(
                "msg.forward",
                &json!({"from_conv": "g-in", "to_conv": "g-out", "msg_id": "m"}),
            )
            .unwrap_err();
        assert!(matches!(err, Deny::ConvNotAllowed { .. }), "{err:?}");
        assert!(err.to_string().contains("g-out"));

        // 两个都在名单里才放行
        let p = Policy::new(["g-in", "g-out"], true, false);
        assert!(p
            .authorize(
                "msg.forward",
                &json!({"from_conv": "g-in", "to_conv": "g-out", "msg_id": "m"})
            )
            .is_ok());
    }

    #[test]
    fn wildcards_are_predictable() {
        assert!(glob_match("*", "anything"));
        assert!(glob_match("d-*~alice", "d-bob~alice"));
        assert!(!glob_match("d-*~alice", "d-bob~carol"));
        assert!(glob_match("g-*", "g-abc"));
        assert!(!glob_match("g-*", "d-abc"));
        assert!(glob_match("g-a*c", "g-abc"));
        // 通配不是正则：点号是字面量
        assert!(!glob_match("g.a", "gxa"));
    }

    /// 多个通配段、且**中段长度 > 1** 的用例。
    ///
    /// 为什么专门写这一条：`glob_match` 里推进位置的写法是
    /// `rest = &rest[i + part.len()..]`。变异测试发现把 `+` 改成 `-` 或 `*`
    /// 都能"通过"——因为原有用例里中段要么只有一个、要么长度为 1，
    /// 算错位置也碰巧还能匹配上。下面这个用例让三种写法给出不同结果：
    /// `+` → true；`-` → 下标下溢 panic；`*` → 跳过 `X`，返回 false。
    #[test]
    fn wildcards_advance_by_segment_length_not_by_accident() {
        assert!(
            glob_match("a*BBB*X*d", "a??BBBXd"),
            "中段 BBB 长 3，推进位置必须是 i+len"
        );
        // 中段出现在开头附近：`i - len` 会下溢，这里必须正常返回
        assert!(glob_match("a*bc*d", "abcd"));
    }

    /// 路径穿越负向用例（#655 问题 3）：`g-1/../../blocks/victim` 以前会命中
    /// `g-*` 白名单。严格分段校验必须在 glob 之前，任何变形都不得放行。
    #[test]
    fn path_traversal_candidates_are_rejected_before_glob() {
        let p = Policy::new(["g-*"], true, false);
        let bad = [
            "g-1/../../blocks/victim",
            "g-1/../g-2",
            "../blocks/victim",
            "..%2f",
            "%2e%2e%2f",
            "%2e%2e/blocks/victim",
            // 双重编码：%252e → %2e → .
            "%252e%252e%252fblocks%252fvictim",
            "a\\..\\b",
            "g-1\\..\\blocks",
            "/etc/passwd",
            "//server/share",
            "C:\\Windows\\system32",
            "g-1\n",
            "g-1\t",
            "g-1%00",
            "g-1/empty//segment",
            "g-1/.",
            "g-1/..",
            "",
        ];
        for conv in bad {
            assert!(
                !p.conv_allowed(conv),
                "穿越候选必须被拒：{conv:?}（白名单 g-*）"
            );
            assert!(
                !glob_match("g-*", conv),
                "glob 层也要在匹配前拒绝：{conv:?}"
            );
            assert!(
                !glob_match("*", conv),
                "即使模式是 `*` 也不能放行穿越输入：{conv:?}"
            );
        }
    }

    /// 合法会话 id（含通配模式对应的具体值、直聊 `~` 形态）必须照常通过，
    /// 严格校验不能误伤正常白名单。
    #[test]
    fn legitimate_conv_ids_still_match() {
        let p = Policy::new(["g-*", "d-*~alice"], true, false);
        for ok in ["g-1", "g-abc", "g-1-room", "d-bob~alice", "d-carol~alice"] {
            assert!(p.conv_allowed(ok), "合法会话应放行：{ok:?}");
        }
        // 白名单外的正常 id 仍按 glob 拒绝（不是被校验器误杀）
        assert!(!p.conv_allowed("d-bob~carol"));
        assert!(!p.conv_allowed("x-1"));

        // 精确模式照常工作
        let exact = Policy::new(["g-1"], true, false);
        assert!(exact.conv_allowed("g-1"));
        assert!(!exact.conv_allowed("g-2"));
    }

    /// `retain_allowed` 过滤列表时同样不得保留穿越项（列会话不泄露白名单外内容）。
    #[test]
    fn listing_filter_drops_traversal_entries() {
        let p = Policy::new(["g-*"], true, false);
        let mut convs = vec![
            "g-1".to_string(),
            "g-1/../../blocks/victim".to_string(),
            "g-2".to_string(),
            "..%2f".to_string(),
        ];
        p.retain_allowed(&mut convs);
        assert_eq!(convs, vec!["g-1".to_string(), "g-2".to_string()]);
    }

    #[test]
    fn missing_conv_param_is_reported_as_such() {
        let p = Policy::new(["*"], true, true);
        let err = p.authorize("conv.unread", &json!({})).unwrap_err();
        assert!(matches!(err, Deny::MissingConv(_)), "{err:?}");
    }

    #[test]
    fn unknown_command_is_reported_before_permissions() {
        let p = Policy::none();
        let err = p.authorize("msg.send_for_ai", &json!({})).unwrap_err();
        assert!(matches!(err, Deny::UnknownCommand(_)), "{err:?}");
    }

    /// 渲染出来的表必须**每条命令一行**，且两个二进制看到同一份文案。
    /// 这条测试挡的是"改了一处、另一处还是旧文案"。
    #[test]
    fn rendered_policy_covers_every_command_once() {
        let p = Policy::new(["g-1"], true, false);
        let text = render(&p);
        assert!(text.contains("权限控制中心"), "{text}");
        assert!(text.contains("g-1"), "白名单要显示出来：{text}");

        let rows = text
            .lines()
            .filter(|l| l.contains(" 允许") || l.contains(" 拒绝 — "))
            .count();
        assert_eq!(rows, crate::CATALOG.len(), "每条命令一行：{text}");

        // 同一份策略渲染两次必须逐字节相同（不能有隐藏的随机/时间因素）
        assert_eq!(text, render(&p));
    }

    /// 空策略下：不挂会话的读命令可用，写命令一律拒绝。
    #[test]
    fn rendered_policy_reflects_the_empty_policy() {
        let text = render(&Policy::none());
        assert!(text.contains("（空 = 任何会话都不允许）"), "{text}");
        assert!(text.contains("  写权限       关"), "{text}");
        assert!(text.contains("msg.send"), "{text}");
        assert!(
            text.lines()
                .any(|l| l.starts_with("msg.send") && l.contains("拒绝")),
            "空策略下写命令必须被拒：{text}"
        );
    }

    /// 开关为"开"时，表格里必须真的写"开"。
    ///
    /// 变异测试发现：把 `allow_write()` 改成恒 false、`allow_destructive()`
    /// 改成恒 true/false，测试全绿——因为原来的渲染测试只验了空策略下的"关"。
    /// 渲染是**给人看的运维界面**，写错一个开关的读数比崩溃更难发现。
    #[test]
    fn render_shows_switches_as_enabled_when_granted() {
        let text = render(&Policy::new(["g-1"], true, true));
        assert!(text.contains("写权限       开"), "{text}");
        assert!(text.contains("破坏性权限   开"), "{text}");

        let text = render(&Policy::new(["g-1"], false, false));
        assert!(text.contains("写权限       关"), "{text}");
        assert!(text.contains("破坏性权限   关"), "{text}");
    }

    /// 渲染时的"探针会话"必须来自白名单，而不是随便一个字符串。
    ///
    /// 这条挡三种变异：探针返回空串（→ 所有会话命令都报"缺参数"）、
    /// 返回一个不在名单里的假 id（→ 全被拒）、以及把带 `*` 的模式原样当会话。
    #[test]
    fn render_probes_with_a_conversation_from_the_allowlist() {
        // 具体会话：conv.unread 必须显示"允许"
        let text = render(&Policy::new(["g-1"], true, false));
        assert!(
            text.lines()
                .any(|l| l.starts_with("conv.unread") && l.contains("允许")),
            "探针必须用白名单里的 g-1：{text}"
        );

        // 通配模式：探针要把 `*` 换成真实片段，否则 `g-*` 匹配不上自己
        let text = render(&Policy::new(["g-*"], true, false));
        assert!(
            text.lines()
                .any(|l| l.starts_with("conv.unread") && l.contains("允许")),
            "带 * 的模式必须换成具体会话再试：{text}"
        );

        // 计数必须是真数出来的，不是恒 0（`allowed += 1` 被改成 `*= 1` 时会露馅）
        assert!(
            !text.contains("可执行 0 /"),
            "有可用命令时计数不该是 0：{text}"
        );
    }

    /// `from_env` 三个开关都要真的读环境变量。
    ///
    /// 这条会改进程级环境变量，所以**只能有这一个测试碰这三个键**。
    /// 变异测试发现 `env_flag` 恒 true / 恒 false 都能存活——因为之前
    /// `from_env` 一次都没被测过。
    #[test]
    fn from_env_reads_all_three_switches() {
        std::env::set_var("WXLIKE_AGENT_ALLOW_CONV", "g-1, d-*~alice");
        std::env::set_var("WXLIKE_AGENT_ALLOW_WRITE", "yes");
        std::env::set_var("WXLIKE_AGENT_ALLOW_DESTRUCTIVE", "1");
        let p = Policy::from_env();
        assert_eq!(
            p.conv_patterns(),
            ["g-1".to_string(), "d-*~alice".to_string()]
        );
        assert!(p.allow_write(), "yes 应当算开");
        assert!(p.allow_destructive(), "1 应当算开");

        // 关掉：未设置 / 0 都算关
        std::env::remove_var("WXLIKE_AGENT_ALLOW_WRITE");
        std::env::set_var("WXLIKE_AGENT_ALLOW_DESTRUCTIVE", "0");
        let p = Policy::from_env();
        assert!(!p.allow_write(), "没设置就是关");
        assert!(!p.allow_destructive(), "0 就是关");

        std::env::remove_var("WXLIKE_AGENT_ALLOW_CONV");
        std::env::remove_var("WXLIKE_AGENT_ALLOW_DESTRUCTIVE");
    }

    /// 命令行开关必须能叠加到环境变量策略上，且破坏性必然带写。
    #[test]
    fn grants_are_additive_and_destructive_implies_write() {
        let mut p = Policy::none();
        p.extend_convs(["g-1", "", "d-*~a"]);
        assert_eq!(
            p.conv_patterns(),
            ["g-1".to_string(), "d-*~a".to_string()],
            "空串要被忽略"
        );
        assert!(!p.allow_write());
        p.grant_destructive();
        assert!(p.allow_write(), "开破坏性必须同时开写");
        assert!(p.allow_destructive());

        let mut p = Policy::new(["g-1"], true, false);
        p.extend_convs(["g-2"]);
        assert!(p.conv_allowed("g-2"), "追加的模式要生效");
        assert!(p.allow_write(), "grant 不该把已有权限关掉");
    }

    #[test]
    fn listing_filters_out_conversations_outside_the_allowlist() {
        let p = Policy::new(["g-1"], true, false);
        let mut convs = vec!["g-1".to_string(), "g-2".to_string()];
        p.retain_allowed(&mut convs);
        assert_eq!(convs, vec!["g-1".to_string()]);
    }

    #[test]
    fn glob_reserves_the_suffix_before_scanning_middle_segments() {
        // H-03：`a*b*bc` 至少需要 a + b + bc；`abc` 不能被中间 `*` 吞掉 bc。
        assert!(!glob_match("a*b*bc", "abc"), "suffix was double-spent");
        assert!(glob_match("a*b*bc", "abbc"));
        assert!(glob_match("g-*-room", "g-1-room"));
        assert!(!glob_match("g-*-room", "g-1-Room"));
        assert!(!glob_match("a*a", "a"), "two literals need two a's");
    }
}
