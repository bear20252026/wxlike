//! scope 模型：[`Scope`] 条目、[`ScopeSet`] 集合、类别短名与选择器交集。
//!
//! 从原 `auth.rs` 按"scope 模型"职责原样搬来；空集默认拒绝与 glob 交集口径不变。

use super::*;

/// 一个 scope 条目：`类别:选择器`，例如 `conv:g-*`、`media:*`、`admin:*`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub class: ScopeClass,
    pub selector: String,
}

impl Scope {
    /// 解析一个条目。类别不认识就返回 `None`（**不猜**，猜错等于放权）。
    pub fn parse(raw: &str) -> Option<Self> {
        let (class, selector) = raw.split_once(':')?;
        let class = match class {
            "account" => ScopeClass::Account,
            "conv" => ScopeClass::Conversation,
            "content" => ScopeClass::Content,
            "media" => ScopeClass::Media,
            "payment" => ScopeClass::Payment,
            "admin" => ScopeClass::Admin,
            _ => return None,
        };
        let selector = selector.trim();
        if selector.is_empty() {
            return None;
        }
        Some(Self {
            class,
            selector: selector.to_string(),
        })
    }

    /// 规范写法：`conv:g-1`、`media:*`。错误消息与摘要都用这个形态，
    /// 与令牌里的 `scope` 字段逐字对齐，人才对得上。
    pub fn as_token(&self) -> String {
        format!("{}:{}", short_class(self.class), self.selector)
    }

    fn matches(&self, class: ScopeClass, resource: &str) -> bool {
        self.class == class && glob_match(&self.selector, resource)
    }
}

/// 类别在令牌里的短名（`Conversation` → `conv`）。
pub(super) fn short_class(class: ScopeClass) -> &'static str {
    match class {
        ScopeClass::Account => "account",
        ScopeClass::Conversation => "conv",
        ScopeClass::Content => "content",
        ScopeClass::Media => "media",
        ScopeClass::Payment => "payment",
        ScopeClass::Admin => "admin",
    }
}

/// 一组 scope。空集 = 什么都不许（与 `Policy` 的默认拒绝一致）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopeSet {
    entries: Vec<Scope>,
    /// 解析失败的条目。保留下来是为了**启动时报错**而不是静默丢权限。
    invalid: Vec<String>,
}

impl ScopeSet {
    /// 用空格或逗号分隔解析（OAuth 的 `scope` 是空格分隔，配置文件里常用逗号）。
    pub fn parse(raw: &str) -> Self {
        let mut set = ScopeSet::default();
        // 单独的 `*` = 六类全开。允许这个写法是为了本地开发与"全权授予"的可读性；
        // 它不解析成 `*:*` 是因为错误消息里要能看出具体是哪一类被拒。
        let raw = if raw.trim() == "*" {
            "account:* conv:* content:* media:* payment:* admin:*"
        } else {
            raw
        };
        for token in raw
            .split([' ', ','])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match Scope::parse(token) {
                Some(scope) => set.entries.push(scope),
                None => set.invalid.push(token.to_string()),
            }
        }
        set
    }

    pub fn invalid(&self) -> &[String] {
        &self.invalid
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[Scope] {
        &self.entries
    }

    /// 某类别 + 某资源是否在授权范围内。
    pub fn allows(&self, class: ScopeClass, resource: &str) -> bool {
        self.entries.iter().any(|s| s.matches(class, resource))
    }

    /// 交集：**只收窄**。两个来源都允许的才算有效授权。
    ///
    /// 结果写的是**语义交集**，不是左侧原样保留：`conv:*` ∩ `conv:g-1`
    /// 必须得到 `conv:g-1`。否则受限 grant 收不窄宽 token，代理/MCP 就能
    /// 越过授予范围。
    pub fn intersect(&self, other: &ScopeSet) -> ScopeSet {
        let mut entries: Vec<Scope> = Vec::new();
        for left in &self.entries {
            for right in &other.entries {
                if left.class != right.class {
                    continue;
                }
                let Some(selector) = selector_intersection(&left.selector, &right.selector) else {
                    continue;
                };
                push_unique_scope(&mut entries, left.class, selector);
            }
        }
        ScopeSet {
            entries,
            invalid: Vec::new(),
        }
    }
}

fn push_unique_scope(entries: &mut Vec<Scope>, class: ScopeClass, selector: String) {
    if entries
        .iter()
        .any(|entry| entry.class == class && entry.selector == selector)
    {
        return;
    }
    entries.push(Scope { class, selector });
}

/// 两个选择器的语义交集；算不出精确交集时返回 `None`（保守拒绝）。
/// 两个选择器的语义交集；算不出精确交集时返回 `None`（保守拒绝）。
///
/// 常见形态（`*`、精确资源、`prefix*`）给出精确结果；两个复杂 glob
/// 不猜，直接当无交集，避免把错误模式当成授权。
fn selector_intersection(a: &str, b: &str) -> Option<String> {
    if a == "*" {
        return Some(b.to_string());
    }
    if b == "*" {
        return Some(a.to_string());
    }
    if !a.contains('*') {
        return glob_match(b, a).then(|| a.to_string());
    }
    if !b.contains('*') {
        return glob_match(a, b).then(|| b.to_string());
    }
    let a_prefix = a.strip_suffix('*').filter(|p| !p.contains('*'))?;
    let b_prefix = b.strip_suffix('*').filter(|p| !p.contains('*'))?;
    let (longer, shorter) = if a_prefix.len() >= b_prefix.len() {
        (a_prefix, b_prefix)
    } else {
        (b_prefix, a_prefix)
    };
    if longer.starts_with(shorter) {
        return Some(format!("{longer}*"));
    }
    None
}
