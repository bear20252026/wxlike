//! `wxlike-moderation` — P4 内容审核能力层（ADR-20 第二层：moderation-service）。
//!
//! 定位：**只回答"这条内容是什么"，不决定"这次请求放不放行"**。调用方是
//! 发送管线（先审后发/先发后审由 [`Mode`] 配置）与举报工单（举报复核）。
//! 风控在 `wxlike_risk`，两者互不调用——这是 ADR-20 的硬边界。
//!
//! # 为什么不是"包含敏感词就封"
//!
//! 真实绕过几乎不靠新词，靠**变形**：`敏 感 词`、`敏\u{200b}感词`、
//! `５２０`（全角）、`p0rn`（数字替换）。所以匹配前先做归一化：
//!
//! 1. NFKC 等价折叠：全角 → 半角（含全角数字/字母）、数学字母数字符号、常见连字
//!    （含 U+FB00 ﬀ→ff）、康熙部首 U+2F00–2FD5 → 统一汉字；
//! 2. 删除零宽字符与格式控制符（U+200B–U+200F、U+202A–202E、U+2060–206F、
//!    U+FEFF、U+00AD）、组合附加符（U+0300–036F 等组合区）、Hangul filler
//!    （U+115F/U+1160/U+3164/U+FFA0）与变体选择符（U+FE00–FE0F、U+E0100–E01EF）；
//! 3. 小写化（含西里尔/希腊大小写；U+0130 İ 特判为 i，避免组合点残留）；
//! 4. 同形字 confusable 折叠（常见西里尔/希腊/拉丁扩展 → Latin/ASCII）；
//! 5. 常见 leet 替换（0→o、1→i、3→e、4→a、5→s、7→t、@→a、$→s）；
//! 6. 保留字母、数字与 CJK 表意文字（含扩展 B–F）；空格与标点被抹掉，
//!    `敏-感-词` 归一后连成词；**未知非 ASCII 替换为标记符而非静默删除**，
//!    避免 `p<同形字>rn` 被删成 `prn` 而漏匹配。
//!
//! 归一化是**双向**的：词表也走同一条管线，否则规则本身会被变形绕过。
//!
//! # 分级
//!
//! * [`Severity::Block`] — 硬违规（色情/暴恐/诈骗），任何模式下都拒绝；
//! * [`Severity::Review`] — 软违规（辱骂/广告），先审后发时挂起、先发后审时
//!   发布并打标；
//! * 无命中 → [`Outcome::Publish`]。
//!
//! 多模态由 [`MediaJudge`] 注入：本 crate 不做图像/音频模型推理，只定义
//! 调用契约与合并规则（ADR-15：Lexfence 式独立微服务，REST 调用）。

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// 违规分级。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// 软违规：挂起/打标，人工复核。
    Review,
    /// 硬违规：直接拒绝。
    Block,
}

/// 审核模式（合同 §3.14「先审后发/先发后审配置」）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// 先审后发：软违规挂起，人工放行后才投递。
    PreReview,
    /// 先发后审：软违规照常投递但打标，进人工队列。
    PostReview,
}

/// 处置结论（发送管线据此决定投递/挂起/拒绝）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// 正常投递。
    Publish,
    /// 挂起等人工审核（先审后发）。
    Hold,
    /// 投递但打标（先发后审）。
    PublishFlagged,
    /// 拒绝投递。
    Reject,
}

/// 一次判定的完整结果。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub outcome: Outcome,
    /// 命中的标签，稳定排序（同一输入永远同一输出，便于对账与测试）。
    pub labels: Vec<String>,
    /// 命中的最高分级；无命中为 `None`。
    pub severity: Option<Severity>,
}

impl Decision {
    pub fn is_publishable(&self) -> bool {
        matches!(self.outcome, Outcome::Publish | Outcome::PublishFlagged)
    }
}

/// 单次文本扫描的原始结果：只描述"命中了什么"，**不含处置结论**。
///
/// 处置（[`Outcome`]）由 [`Pipeline`] 按 [`Mode`] 映射，避免扫描层在
/// `Severity::Block` 时仍硬编码 `Outcome::Publish` 的 fail-open。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanResult {
    /// 命中的标签，稳定排序。
    pub labels: Vec<String>,
    /// 命中的最高分级；无命中为 `None`。
    pub severity: Option<Severity>,
    /// 输入超过 [`MAX_SCAN_CHARS`] 被 fail-closed 拒绝（未做全文扫描）。
    pub oversize: bool,
}

impl ScanResult {
    /// 是否硬违规（含超长拒绝）：任何模式下都不得 Publish。
    pub fn blocked(&self) -> bool {
        self.severity == Some(Severity::Block)
    }
}

/// 单次扫描输入字符数上限：超限直接 fail-closed（Block），不做无界归一化/trie 扫描。
pub const MAX_SCAN_CHARS: usize = 20_000;

/// 多模态判定接口（图像/音频/视频由外部微服务实现）。
pub trait MediaJudge: Send + Sync + 'static {
    fn judge(&self, mime: &str, bytes: &[u8]) -> MediaVerdict;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaVerdict {
    Clean,
    Review,
    Block,
}

/// 词条：`(词, 标签, 分级)`。
#[derive(Clone, Debug)]
pub struct Rule {
    pub term: String,
    pub label: String,
    pub severity: Severity,
}

impl Rule {
    pub fn new(term: &str, label: &str, severity: Severity) -> Self {
        Self {
            term: normalize(term),
            label: label.to_string(),
            severity,
        }
    }
}

/// 字符 trie（词表规模是几十到几万条，逐条 `contains` 是 O(n·m)；
/// trie 是 O(m)，且不需要引入 Aho-Corasick 依赖）。
#[derive(Default)]
struct Node {
    children: HashMap<char, usize>,
    /// 该节点结束的词：`(标签, 分级)`。
    ends: Vec<(String, Severity)>,
}

pub struct Moderator {
    nodes: Vec<Node>,
    rules: Vec<Rule>,
}

impl Moderator {
    pub fn new(rules: Vec<Rule>) -> Self {
        let mut nodes = vec![Node::default()];
        for rule in &rules {
            let end = insert_term(&mut nodes, &rule.term);
            nodes[end].ends.push((rule.label.clone(), rule.severity));
        }
        Self { nodes, rules }
    }

    /// 内置演示词表。真实部署由运营导入（本 crate 不内嵌任何第三方词库）。
    pub fn with_builtin_rules() -> Self {
        use Severity::{Block, Review};
        let raw: &[(&str, &str, Severity)] = &[
            ("色情", "porn", Block),
            ("裸聊", "porn", Block),
            ("porn", "porn", Block),
            ("暴恐", "violence", Block),
            ("恐怖袭击", "violence", Block),
            ("诈骗", "fraud", Block),
            ("洗钱", "fraud", Block),
            ("博彩", "fraud", Block),
            ("加我微信", "ad", Review),
            ("加v", "ad", Review),
            ("刷单", "ad", Review),
            ("代开发票", "ad", Review),
            ("傻逼", "abuse", Review),
            ("fuck", "abuse", Review),
        ];
        Self::new(raw.iter().map(|(t, l, s)| Rule::new(t, l, *s)).collect())
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// 文本扫描（归一化 + trie 扫描）。
    ///
    /// 只返回 [`ScanResult`]（标签 + 最高分级），**不产出 [`Outcome`]**：
    /// 处置结论由 [`Pipeline::judge_text`] 按模式映射，Block 必然落到 Reject，
    /// 杜绝旧实现"命中 Block 仍硬编码 Publish"的 fail-open。
    pub fn scan(&self, text: &str) -> ScanResult {
        // 长度上限 fail-closed：超长输入不做无界处理，直接按 Block 拒绝并打标。
        if text.chars().count() > MAX_SCAN_CHARS {
            return ScanResult {
                labels: vec!["input_too_long".to_string()],
                severity: Some(Severity::Block),
                oversize: true,
            };
        }
        let hay = normalize(text);
        let chars: Vec<char> = hay.chars().collect();
        let mut hits: Vec<(String, Severity)> = Vec::new();
        for start in 0..chars.len() {
            let mut cur = 0usize;
            for ch in chars.iter().skip(start) {
                let Some(&next) = self.nodes[cur].children.get(ch) else {
                    break;
                };
                cur = next;
                for (label, severity) in &self.nodes[cur].ends {
                    hits.push((label.clone(), *severity));
                }
            }
        }
        if hits.is_empty() {
            return ScanResult {
                labels: Vec::new(),
                severity: None,
                oversize: false,
            };
        }
        hits.sort();
        hits.dedup();
        let severity = hits.iter().map(|(_, s)| *s).max();
        ScanResult {
            labels: hits.into_iter().map(|(l, _)| l).collect(),
            severity,
            oversize: false,
        }
    }
}

/// 审核管线：模式 + 词表 + 可选多模态。
pub struct Pipeline {
    mode: Mode,
    moderator: Moderator,
    media: Option<Arc<dyn MediaJudge>>,
}

impl Pipeline {
    pub fn new(mode: Mode, moderator: Moderator) -> Self {
        Self {
            mode,
            moderator,
            media: None,
        }
    }

    pub fn with_media(mut self, judge: Arc<dyn MediaJudge>) -> Self {
        self.media = Some(judge);
        self
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// 文本判定：扫描结果 + 模式 → 处置结论。
    ///
    /// Block（含超长 fail-closed）在任何模式下都映射为 [`Outcome::Reject`]，
    /// 扫描层不再硬编码 Publish。
    pub fn judge_text(&self, text: &str) -> Decision {
        let scan = self.moderator.scan(text);
        let outcome = self.outcome_for(scan.severity);
        Decision {
            outcome,
            labels: scan.labels,
            severity: scan.severity,
        }
    }

    /// 文本 + 媒体合并判定：取两者更严的结论。
    pub fn judge(&self, text: &str, media: Option<(&str, &[u8])>) -> Decision {
        let mut decision = self.judge_text(text);
        let Some((mime, bytes)) = media else {
            return decision;
        };
        let Some(judge) = self.media.as_ref() else {
            // 没有多模态能力时不假装干净：带媒体的内容进人工队列
            // （先审后发模式仍会挂起，先发后审模式打标）。
            decision.labels.push("media_unscanned".into());
            decision.labels.sort();
            decision.labels.dedup();
            if decision.severity.is_none() {
                decision.severity = Some(Severity::Review);
            }
            decision.outcome = self.outcome_for(decision.severity);
            return decision;
        };
        match judge.judge(mime, bytes) {
            MediaVerdict::Clean => decision,
            MediaVerdict::Review => {
                decision.labels.push("media_review".into());
                decision.labels.sort();
                decision.labels.dedup();
                if decision.severity.is_none() {
                    decision.severity = Some(Severity::Review);
                }
                decision.outcome = self.outcome_for(decision.severity);
                decision
            }
            MediaVerdict::Block => {
                decision.labels.push("media_block".into());
                decision.labels.sort();
                decision.labels.dedup();
                decision.severity = Some(Severity::Block);
                decision.outcome = Outcome::Reject;
                decision
            }
        }
    }

    fn outcome_for(&self, severity: Option<Severity>) -> Outcome {
        match (severity, self.mode) {
            (None, _) => Outcome::Publish,
            // 硬违规：任何模式都不投递
            (Some(Severity::Block), _) => Outcome::Reject,
            (Some(Severity::Review), Mode::PreReview) => Outcome::Hold,
            (Some(Severity::Review), Mode::PostReview) => Outcome::PublishFlagged,
        }
    }
}

/// 未知非 ASCII 字符的替换标记（U+FFFD）。
///
/// 不能静默删除未知字符：删除会让 `p<同形字>rn` 退化成 `prn` 而漏匹配；
/// 替换成永不命中词表的标记既阻止相邻字符被错误拼接，又保留"这里有个字符"
/// 的事实。已知同形字（西里尔/希腊/数学字母/全角）在 [`fold_confusable`] 折叠。
const UNKNOWN_MARKER: char = '\u{FFFD}';

/// 归一化：NFKC 等价折叠（全角/数学字母/兼容连字）+ 同形字 confusable 折叠
/// （西里尔/希腊/拉丁扩展）+ 小写 + leet；保留 CJK 表意文字（含扩展 B–F），
/// 分隔符抹除，未知非 ASCII 替换为 `UNKNOWN_MARKER` 而非删除。
///
/// 词表与待审文本走同一条管线（见 [`Rule::new`]），避免规则本身被变形绕过。
pub fn normalize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for raw in input.chars() {
        // 零宽/格式控制、组合附加符、Hangul filler、变体选择符直接剥离：
        // 这些字符不承载词义，插入它们是常见变形绕过；剥离而非替换标记，
        // 否则组合符会把相邻字母隔开（如 p+组合重音+orn）。
        if is_stripped(raw) {
            continue;
        }
        // 兼容连字展开（NFKC 常见项，静态表，不引新依赖）
        if let Some(expanded) = compatibility_expand(raw) {
            for c in expanded.chars() {
                push_normalized(&mut out, c);
            }
            continue;
        }
        // 康熙部首 U+2F00–2FD5 按 NFKC 等价映射到统一汉字（静态表），
        // 避免部首被当成未知字符替换成标记而漏匹配。
        if let Some(han) = kangxi_radical(raw) {
            push_normalized(&mut out, han);
            continue;
        }
        // 特殊大小写：U+0130 İ 的 to_lowercase 会产生 i + 组合点（U+0307），
        // 直接折叠成 i，避免组合点残留成 U+FFFD 标记。
        // 全角 ASCII 区（！..～）→ 半角；全角空格 → 普通空格
        let ch = if raw == '\u{0130}' {
            'i'
        } else if ('\u{FF01}'..='\u{FF5E}').contains(&raw) {
            char::from_u32(raw as u32 - 0xFEE0).unwrap_or(raw)
        } else if raw == '\u{3000}' {
            ' '
        } else {
            raw
        };
        // to_lowercase 覆盖西里尔/希腊大小写（ASCII 同样覆盖）
        for lower in ch.to_lowercase() {
            let folded = fold_confusable(lower);
            let mapped = leet_map(folded);
            push_normalized(&mut out, mapped);
        }
    }
    out
}

/// 单个字符进入归一化输出前的分类：字母数字/CJK 保留；空白与分隔符丢弃；
/// 其余未知字符替换为标记（不静默删除）。
fn push_normalized(out: &mut String, ch: char) {
    if ch.is_ascii_alphanumeric() || is_cjk_ideograph(ch) {
        out.push(ch);
    } else if ch.is_whitespace() || is_separator(ch) {
        // 空格/标点抹除：`敏-感-词` 归一后连成词（既有防绕过行为）
    } else {
        out.push(UNKNOWN_MARKER);
    }
}

/// leet 数字/符号替换（在同形字折叠之后执行）。
fn leet_map(ch: char) -> char {
    match ch {
        '0' => 'o',
        '1' => 'i',
        '3' => 'e',
        '4' => 'a',
        '5' => 's',
        '7' => 't',
        '@' => 'a',
        '$' => 's',
        other => other,
    }
}

/// 常见同形字 → 对应 Latin/ASCII。只收录可确定映射的字符；未收录的未知
/// 非 ASCII 由 [`push_normalized`] 替换为标记，而不是删除。
fn fold_confusable(ch: char) -> char {
    if let Some(mapped) = math_alphanumeric(ch) {
        return mapped;
    }
    match ch {
        // 西里尔小写同形字（issue 关键：о U+043E → o，否则 "pоrn" 被删成 "prn"）
        '\u{0430}' => 'a', // а
        '\u{0435}' => 'e', // е
        '\u{043E}' => 'o', // о
        '\u{0440}' => 'p', // р
        '\u{0441}' => 'c', // с
        '\u{0445}' => 'x', // х
        '\u{0443}' => 'y', // у
        '\u{0456}' => 'i', // і
        '\u{043A}' => 'k', // к
        '\u{043C}' => 'm', // м
        '\u{043D}' => 'h', // н
        '\u{0432}' => 'b', // в
        '\u{0437}' => 'z', // з
        '\u{0442}' => 't', // т
        '\u{0444}' => 'f', // ф
        '\u{0433}' => 'r', // г
        '\u{043B}' => 'l', // л
        '\u{0434}' => 'd', // д
        '\u{043F}' => 'n', // п
        '\u{0447}' => 'q', // ч
        '\u{0448}' => 'w', // ш
        '\u{044D}' => 'e', // э
        '\u{044A}' => 'b', // ъ
        '\u{044C}' => 'b', // ь
        // 希腊小写同形字
        '\u{03B1}' => 'a', // α
        '\u{03B5}' => 'e', // ε
        '\u{03BF}' => 'o', // ο
        '\u{03C1}' => 'p', // ρ
        '\u{03C3}' => 'c', // σ
        '\u{03C7}' => 'x', // χ
        '\u{03C5}' => 'u', // υ
        '\u{03B9}' => 'i', // ι
        '\u{03BA}' => 'k', // κ
        '\u{03BC}' => 'm', // μ
        '\u{03BD}' => 'n', // ν
        '\u{03C4}' => 't', // τ
        '\u{03B2}' => 'b', // β
        '\u{03B4}' => 'd', // δ
        '\u{03B6}' => 'z', // ζ
        '\u{03BB}' => 'l', // λ
        '\u{03C6}' => 'f', // φ
        '\u{03B3}' => 'y', // γ（外观近似 y）
        // Latin 扩展/兼容同形
        '\u{0131}' => 'i', // ı
        '\u{017F}' => 's', // ſ 长 s（历史连写，避免被当成未知字符）
        '\u{00DF}' => 's', // ß（单字符近似折叠）
        other => other,
    }
}

/// 数学字母数字符号 U+1D400–U+1D7FF（粗体/斜体/花体/双线等）→ 普通 ASCII。
/// 各风格块内 A-Z/a-z 占 52 码位、数字块占 10 码位，按偏移换算。
fn math_alphanumeric(ch: char) -> Option<char> {
    let cp = ch as u32;
    const LETTER_BLOCKS: &[(u32, u32)] = &[
        (0x1D400, 0x1D433), // 粗体
        (0x1D434, 0x1D467), // 斜体
        (0x1D468, 0x1D49B), // 粗斜体
        (0x1D49C, 0x1D4CF), // 花体
        (0x1D4D0, 0x1D503), // 粗花体
        (0x1D504, 0x1D537), // 哥特体
        (0x1D538, 0x1D56B), // 双线体
        (0x1D56C, 0x1D59F), // 粗哥特体
        (0x1D5A0, 0x1D5D3), // 无衬线
        (0x1D5D4, 0x1D607), // 粗无衬线
        (0x1D608, 0x1D63B), // 斜无衬线
        (0x1D63C, 0x1D66F), // 粗斜无衬线
        (0x1D670, 0x1D6A3), // 等宽
    ];
    for &(start, end) in LETTER_BLOCKS {
        if (start..=end).contains(&cp) {
            let offset = cp - start;
            let ascii: u32 = if offset < 26 {
                u32::from(b'A') + offset
            } else {
                u32::from(b'a') + (offset - 26)
            };
            return Some(ascii as u8 as char);
        }
    }
    const DIGIT_BLOCKS: &[(u32, u32)] = &[
        (0x1D7CE, 0x1D7D7), // 粗体数字
        (0x1D7D8, 0x1D7E1), // 双线数字
        (0x1D7E2, 0x1D7EB), // 无衬线数字
        (0x1D7EC, 0x1D7F5), // 粗无衬线数字
        (0x1D7F6, 0x1D7FF), // 等宽数字
    ];
    for &(start, end) in DIGIT_BLOCKS {
        if (start..=end).contains(&cp) {
            return Some((u32::from(b'0') + (cp - start)) as u8 as char);
        }
    }
    None
}

/// 常见兼容连字展开（NFKC 兼容分解的高频子集）。
fn compatibility_expand(ch: char) -> Option<&'static str> {
    match ch {
        '\u{FB00}' => Some("ff"),
        '\u{FB01}' => Some("fi"),
        '\u{FB02}' => Some("fl"),
        '\u{FB03}' => Some("ffi"),
        '\u{FB04}' => Some("ffl"),
        '\u{FB05}' => Some("st"),
        '\u{FB06}' => Some("st"),
        _ => None,
    }
}

/// 不承载词义、可安全剥离的字符：零宽/格式控制、组合附加符、Hangul filler、
/// 变体选择符。**未知字符不在此列**——它们仍由 [`push_normalized`] 替换为
/// U+FFFD 标记，绝不静默删除。
fn is_stripped(ch: char) -> bool {
    matches!(
        ch as u32,
        // 零宽与格式控制（含 bidi 控制、不可见运算符、BOM、软连字符）
        0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0x00AD
        // 变体选择符（含补充平面 VS17–VS256）
            | 0xFE00..=0xFE0F
            | 0xE0100..=0xE01EF
        // Hangul 填充符（ choseong/jungseong filler、兼容 filler）
            | 0x115F
            | 0x1160
            | 0x3164
            | 0xFFA0
        // 组合附加符主区块（拉丁/希腊/西里尔/符号/半角组合）
            | 0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

/// 康熙部首 U+2F00–U+2FD5 → 统一汉字（NFKC 等价分解，214 项静态表，
/// 由 Python `unicodedata.normalize("NFKC", ...)` 生成，不引入依赖）。
/// 部首映射结果是 CJK 表意文字，走 [`push_normalized`] 保留；表外码位返回 `None`。
const KANGXI_RADICALS: [char; 214] = [
    '一', '丨', '丶', '丿', '乙', '亅', '二', '亠', '人', '儿', '入', '八', '冂', '冖', '冫', '几',
    '凵', '刀', '力', '勹', '匕', '匚', '匸', '十', '卜', '卩', '厂', '厶', '又', '口', '囗', '土',
    '士', '夂', '夊', '夕', '大', '女', '子', '宀', '寸', '小', '尢', '尸', '屮', '山', '巛', '工',
    '己', '巾', '干', '幺', '广', '廴', '廾', '弋', '弓', '彐', '彡', '彳', '心', '戈', '戶', '手',
    '支', '攴', '文', '斗', '斤', '方', '无', '日', '曰', '月', '木', '欠', '止', '歹', '殳', '毋',
    '比', '毛', '氏', '气', '水', '火', '爪', '父', '爻', '爿', '片', '牙', '牛', '犬', '玄', '玉',
    '瓜', '瓦', '甘', '生', '用', '田', '疋', '疒', '癶', '白', '皮', '皿', '目', '矛', '矢', '石',
    '示', '禸', '禾', '穴', '立', '竹', '米', '糸', '缶', '网', '羊', '羽', '老', '而', '耒', '耳',
    '聿', '肉', '臣', '自', '至', '臼', '舌', '舛', '舟', '艮', '色', '艸', '虍', '虫', '血', '行',
    '衣', '襾', '見', '角', '言', '谷', '豆', '豕', '豸', '貝', '赤', '走', '足', '身', '車', '辛',
    '辰', '辵', '邑', '酉', '釆', '里', '金', '長', '門', '阜', '隶', '隹', '雨', '靑', '非', '面',
    '革', '韋', '韭', '音', '頁', '風', '飛', '食', '首', '香', '馬', '骨', '高', '髟', '鬥', '鬯',
    '鬲', '鬼', '魚', '鳥', '鹵', '鹿', '麥', '麻', '黃', '黍', '黑', '黹', '黽', '鼎', '鼓', '鼠',
    '鼻', '齊', '齒', '龍', '龜', '龠',
];

fn kangxi_radical(ch: char) -> Option<char> {
    let cp = ch as u32;
    if (0x2F00..=0x2FD5).contains(&cp) {
        Some(KANGXI_RADICALS[(cp - 0x2F00) as usize])
    } else {
        None
    }
}

/// CJK 表意文字（含扩展 A–F 与兼容表意）。扩展汉字不得被静默丢弃。
fn is_cjk_ideograph(ch: char) -> bool {
    matches!(ch as u32,
        0x2E80..=0x2EFF   // CJK 部首补充
        | 0x3400..=0x4DBF // 扩展 A
        | 0x4E00..=0x9FFF // 基本汉字
        | 0xF900..=0xFAFF // 兼容表意
        | 0x20000..=0x2A6DF // 扩展 B
        | 0x2A700..=0x2B73F // 扩展 C/D
        | 0x2B740..=0x2B81F // 扩展 E
        | 0x2B820..=0x2CEAF // 扩展 F
        | 0x2F800..=0x2FA1F // 兼容表意补充
    )
}

/// 分隔符/标点：空白由 `char::is_whitespace` 覆盖；这里补 ASCII 标点与
/// CJK/排版标点（全角标点已在前面转半角，此处兜底 CJK 标点区与通用标点区）。
fn is_separator(ch: char) -> bool {
    if ch.is_ascii_punctuation() {
        return true;
    }
    matches!(ch as u32,
        0x3000..=0x303F   // CJK 符号和标点（。、「」『』等）
        | 0x2010..=0x2027 // 连字符、引号、省略号、项目符号
        | 0x2030..=0x205E // 千分号、箭头、省略号等
    )
}

/// 把词逐字插进 trie，返回词尾节点下标（已有前缀就复用）。
fn insert_term(nodes: &mut Vec<Node>, term: &str) -> usize {
    let mut cur = 0usize;
    for ch in term.chars() {
        cur = child_or_insert(nodes, cur, ch);
    }
    cur
}

/// 取 `cur` 的 `ch` 子节点；没有就新建一个。
fn child_or_insert(nodes: &mut Vec<Node>, cur: usize, ch: char) -> usize {
    if let Some(&idx) = nodes[cur].children.get(&ch) {
        return idx;
    }
    nodes.push(Node::default());
    let idx = nodes.len() - 1;
    nodes[cur].children.insert(ch, idx);
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_evasion() {
        assert_eq!(normalize("敏 感 词"), "敏感词");
        assert_eq!(normalize("敏\u{200b}感-词"), "敏感词");
        assert_eq!(normalize("ＰＯＲＮ"), "porn");
        assert_eq!(normalize("p0rn"), "porn");
        assert_eq!(normalize("5p4m"), "spam");
    }

    #[test]
    fn cyrillic_confusable_is_folded_and_caught() {
        // 西里尔 о U+043E 曾被直接删除，"pоrn" 退化成 "prn" 漏检；现在折叠为 o。
        let text = "p\u{043e}rn";
        assert_eq!(normalize(text), "porn");
        let scan = Moderator::with_builtin_rules().scan(text);
        assert_eq!(scan.severity, Some(Severity::Block));
        assert!(scan.labels.contains(&"porn".to_string()));
        // 先发后审也不放硬违规
        let p = Pipeline::new(Mode::PostReview, Moderator::with_builtin_rules());
        assert_eq!(p.judge_text(text).outcome, Outcome::Reject);
    }

    #[test]
    fn greek_confusable_is_folded_and_caught() {
        let text = "p\u{03bf}rn"; // 希腊 ο U+03BF
        assert_eq!(normalize(text), "porn");
        let scan = Moderator::with_builtin_rules().scan(text);
        assert_eq!(scan.severity, Some(Severity::Block));
    }

    #[test]
    fn mathematical_letters_are_folded() {
        // 数学粗体小写 o（U+1D428）→ ASCII o
        assert_eq!(normalize("\u{1D428}"), "o");
        let text = "p\u{1D428}rn";
        assert_eq!(normalize(text), "porn");
        assert_eq!(
            Moderator::with_builtin_rules().scan(text).severity,
            Some(Severity::Block)
        );
    }

    #[test]
    fn extended_cjk_is_not_silently_dropped() {
        // 扩展 B 汉字 𠮷 U+20BB7 必须保留（旧 is_cjk 只到 U+9FFF 会丢弃）
        let rare = "\u{20BB7}";
        assert_eq!(normalize(rare), rare);
        // 基本汉字仍正常
        assert_eq!(normalize("色情"), "色情");
    }

    #[test]
    fn unknown_non_ascii_is_replaced_not_deleted() {
        // emoji 等未知字符不得静默删除：替换为标记，阻断相邻拼接且不变成 prn
        let n = normalize("p\u{1F600}rn");
        assert!(n.contains(UNKNOWN_MARKER));
        assert_ne!(n, "prn");
        assert!(!n.contains("porn"), "未知字符占位应阻断错误拼接");
        // 未收录的西里尔/格鲁吉亚字母同样替换为标记而非删除
        let n2 = normalize("p\u{10D0}rn");
        assert!(n2.contains(UNKNOWN_MARKER));
        assert_ne!(n2, "prn");
    }

    #[test]
    fn scan_block_never_publishes() {
        let scan = Moderator::with_builtin_rules().scan("色情");
        assert_eq!(scan.severity, Some(Severity::Block));
        assert!(scan.blocked());
        // ScanResult 本身不带 Outcome；Pipeline 任何模式都映射 Reject
        for mode in [Mode::PreReview, Mode::PostReview] {
            let d = Pipeline::new(mode, Moderator::with_builtin_rules()).judge_text("色情");
            assert_eq!(d.outcome, Outcome::Reject);
            assert_eq!(d.severity, Some(Severity::Block));
        }
    }

    #[test]
    fn oversize_input_fails_closed() {
        let m = Moderator::with_builtin_rules();
        let big = "a".repeat(MAX_SCAN_CHARS + 1);
        let scan = m.scan(&big);
        assert!(scan.oversize);
        assert_eq!(scan.severity, Some(Severity::Block));
        assert!(scan.labels.contains(&"input_too_long".to_string()));
        // 超长在 Pipeline 层也是 Reject（fail-closed），不做无界扫描
        let p = Pipeline::new(Mode::PreReview, Moderator::with_builtin_rules());
        assert_eq!(p.judge_text(&big).outcome, Outcome::Reject);
        // 边界内不触发
        let at_limit = "a".repeat(MAX_SCAN_CHARS);
        assert!(!m.scan(&at_limit).oversize);
    }

    #[test]
    fn fb00_ligature_is_expanded_and_caught() {
        // U+FB00 ﬀ 是 ff 连字（旧表漏收），必须展开成 "ff"。
        assert_eq!(normalize("\u{FB00}"), "ff");
        // f + ﬀ(ff) + uck → "fffuck"，仍包含词表 "fuck"。
        let text = "f\u{FB00}uck";
        assert_eq!(normalize(text), "fffuck");
        let scan = Moderator::with_builtin_rules().scan(text);
        assert_eq!(scan.severity, Some(Severity::Review));
        assert!(scan.labels.contains(&"abuse".to_string()));
    }

    #[test]
    fn combining_marks_are_stripped_and_caught() {
        // 组合附加符（含主区块与扩展区块）插入字母之间不得阻断拼接。
        for mark in [
            '\u{0301}', '\u{0302}', '\u{0483}', '\u{1AB0}', '\u{1DC0}', '\u{20D0}', '\u{FE20}',
        ] {
            let text = format!("p{mark}orn");
            assert_eq!(
                normalize(&text),
                "porn",
                "组合符 U+{:04X} 应被剥离",
                mark as u32
            );
        }
        let scan = Moderator::with_builtin_rules().scan("p\u{0301}orn");
        assert_eq!(scan.severity, Some(Severity::Block));
        assert!(scan.labels.contains(&"porn".to_string()));
    }

    #[test]
    fn hangul_fillers_and_variation_selectors_are_stripped() {
        for ch in [
            '\u{115F}',
            '\u{1160}',
            '\u{3164}',
            '\u{FFA0}',
            '\u{FE00}',
            '\u{E0100}',
        ] {
            let text = format!("p{ch}orn");
            assert_eq!(
                normalize(&text),
                "porn",
                "填充符/变体选择符 U+{:04X} 应被剥离",
                ch as u32
            );
        }
    }

    #[test]
    fn zero_width_and_format_controls_are_stripped() {
        for ch in [
            '\u{200B}', '\u{200C}', '\u{200D}', '\u{202A}', '\u{202E}', '\u{2060}', '\u{2066}',
            '\u{FEFF}', '\u{00AD}',
        ] {
            let text = format!("p{ch}orn");
            assert_eq!(
                normalize(&text),
                "porn",
                "格式控制符 U+{:04X} 应被剥离",
                ch as u32
            );
        }
    }

    #[test]
    fn turkish_dotted_capital_i_folds_to_i_without_marker() {
        // U+0130 İ 的 to_lowercase 是 i + 组合点，必须特判成单个 i。
        assert_eq!(normalize("\u{0130}"), "i");
        let normalized = normalize("p\u{0130}rn");
        assert_eq!(normalized, "pirn");
        assert!(!normalized.contains(UNKNOWN_MARKER));
        // 词表/扫描管线命中：İ 替换 i 的 "ice"。
        let m = Moderator::new(vec![Rule::new("ice", "ice", Severity::Block)]);
        assert_eq!(m.scan("\u{0130}ce").severity, Some(Severity::Block));
    }

    #[test]
    fn long_s_folds_to_s() {
        // U+017F ſ 长 s 不得被当成未知字符替换成标记。
        assert_eq!(normalize("\u{017F}"), "s");
        assert!(!normalize("p\u{017F}orn").contains(UNKNOWN_MARKER));
    }

    #[test]
    fn kangxi_radicals_map_to_unified_hanzi_and_are_caught() {
        // U+2F00 康熙部首「一」→ U+4E00 一。
        assert_eq!(normalize("\u{2F00}"), "一");
        let m = Moderator::new(vec![Rule::new("一", "radical_one", Severity::Block)]);
        assert_eq!(m.scan("\u{2F00}").severity, Some(Severity::Block));
        // U+2F8A 康熙部首「色」→ U+8272 色；与「情」组成内置词「色情」。
        let text = "\u{2F8A}情".to_string();
        assert_eq!(normalize(&text), "色情");
        let scan = Moderator::with_builtin_rules().scan(&text);
        assert_eq!(scan.severity, Some(Severity::Block));
        assert!(scan.labels.contains(&"porn".to_string()));
    }

    #[test]
    fn legal_cjk_and_extension_hanzi_remain_unchanged() {
        assert_eq!(normalize("色情"), "色情");
        assert_eq!(normalize("一"), "一");
        // 扩展 B 汉字 𠮷 U+20BB7 必须保留。
        assert_eq!(normalize("\u{20BB7}"), "\u{20BB7}");
        // 康熙部首映射结果是合法汉字，不产生 U+FFFD 标记。
        assert!(!normalize("\u{2F00}").contains(UNKNOWN_MARKER));
    }
}
