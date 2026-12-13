//! 混元供应商的集成测试。
//!
//! 离线行为（SSE 分片、语言归一、token 过期、401 重登、字符上限、错误映射）
//! 全部在 `src/hunyuan.rs` 的 `#[cfg(test)]` 单测里用 fake transport 覆盖；
//! 本文件只放公开 API 冒烟与**默认不进门禁**的真实联网测试。
//!
//! 手动联网验证（唯一一次，由上层执行，测试门禁不依赖外网）：
//! `cargo test -p wxlike-translation --test hunyuan -- --ignored`

use wxlike_translation::{HunyuanProvider, TranslationProvider};

#[tokio::test]
async fn public_language_normalization_matches_script_table() {
    let cases = [
        ("zh-cn", "zh"),
        ("zh-hans", "zh"),
        ("zh-tw", "zh-TR"),
        ("zh-hant", "zh-TR"),
        ("zh-hk", "zh-TR"),
        ("pt-br", "pt"),
        ("tl", "fil"),
        ("in", "id"),
        ("no", "nl"),
        ("en-US", "en"),
        ("auto", "auto"),
    ];
    for (input, expected) in cases {
        assert_eq!(
            wxlike_translation::normalize_language(input).unwrap(),
            expected,
            "input={input}"
        );
    }
    assert!(wxlike_translation::normalize_language("klingon").is_err());
}

#[tokio::test]
async fn provider_constructs_without_network() {
    // 构造只生成内存 deviceId 与传输对象，不发起请求。
    let provider = HunyuanProvider::new();
    assert!(!provider.device_id().is_empty());
    let _ = provider;
}

/// 真实外网冒烟：默认 `cargo test` 不执行（`#[ignore]`），不进门禁。
/// 已在 vm 实测 `Hello, world --to zh` → “你好，世界”。
#[tokio::test]
#[ignore = "真实腾讯混元外网调用，仅手动验证；离线门禁不得依赖"]
async fn real_hunyuan_smoke_hello_world() {
    let provider = HunyuanProvider::new();
    let out = provider
        .translate("Hello, world", None, "zh")
        .await
        .expect("真实混元翻译应成功");
    assert!(!out.text.trim().is_empty(), "不得返回空串成功");
    assert_eq!(out.provider, "hunyuan");
    assert!(
        out.text
            .chars()
            .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
        "目标 zh 应返回中文译文，实际：{}",
        out.text
    );
}
