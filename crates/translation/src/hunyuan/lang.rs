//! 语言代码权威表与常见写法归一化（逐字来自上游脚本 `SUPPORTED_LANGS`/`LANG_ALIASES`）。

use super::error::HunyuanError;

/// 接口接受的语言代码（权威表，逐字来自脚本 `SUPPORTED_LANGS`）。
pub const SUPPORTED_LANGS: &[&str] = &[
    "zh", "zh-TR", "yue", "en", "ja", "ko", "fr", "de", "es", "pt", "ru", "ar", "it", "th", "tr",
    "vi", "ms", "id", "fil", "hi", "pl", "cs", "nl", "km", "my", "fa", "gu", "ur", "te", "mr",
    "he", "bn", "ta", "uk", "bo", "kk", "mn", "ug",
];

/// 常见写法 → 接口代码（权威表，逐字来自脚本 `LANG_ALIASES`）。
pub const LANG_ALIASES: &[(&str, &str)] = &[
    ("zh-cn", "zh"),
    ("zh-hans", "zh"),
    ("zh-tw", "zh-TR"),
    ("zh-hant", "zh-TR"),
    ("zh-hk", "zh-TR"),
    ("pt-br", "pt"),
    ("in", "id"),
    ("tl", "fil"),
    ("no", "nl"),
];

/// 把 `en-US`、`zh-cn`、`zh-tw`、`pt-br`、`tl`、`in` 等写法归一成上游代码。
///
/// 与脚本不同：未知语言**不**原样交给上游判断，而是返回明确错误，避免静默
/// 回退成默认英文。`auto`/空串归一为 `"auto"`（源语言自动检测）。
pub fn normalize_language(input: &str) -> Result<String, HunyuanError> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Ok("auto".to_string());
    }
    let lower = trimmed.to_lowercase();
    if let Some((_, canonical)) = LANG_ALIASES.iter().find(|(alias, _)| *alias == lower) {
        return Ok((*canonical).to_string());
    }
    if SUPPORTED_LANGS.contains(&trimmed) {
        return Ok(trimmed.to_string());
    }
    if SUPPORTED_LANGS.contains(&lower.as_str()) {
        return Ok(lower);
    }
    let base = lower.split('-').next().unwrap_or(lower.as_str());
    if let Some((_, canonical)) = LANG_ALIASES.iter().find(|(alias, _)| *alias == base) {
        return Ok((*canonical).to_string());
    }
    if SUPPORTED_LANGS.contains(&base) {
        return Ok(base.to_string());
    }
    Err(HunyuanError::unknown_language())
}
