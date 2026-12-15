//! 真实联网冒烟 example：客户端直连腾讯混元（`local_direct` 默认）。
//!
//! 用法：
//! ```sh
//! cargo run -p wxlike-translation --example direct_translate -- "Hello, world" zh-CN
//! # 可选：
//! WXLIKE_TRANSLATION_MODE=server_proxy WXLIKE_TRANSLATION_SERVER_URL=https://your-server \
//!   cargo run -p wxlike-translation --example direct_translate -- "Hello" zh
//! ```
//!
//! 安全：本 example **只打印译文/耗时/模式/供应商**，不打印、不落盘匿名 token
//! （token 仅存在于 `HunyuanProvider` 内存缓存）。它会在启动时显式授予本地 consent
//! （CLI 手动冒烟场景）；真实 App 由 UI 弹窗取得同意后再调用。
//!
//! 离线门禁不运行本 example（它需要外网）；CI 离线测试见 `cargo test -p wxlike-translation`。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_translation::{
    DirectClientConfig, DirectTranslateRequest, DirectTranslationClient, TranslationMode,
};

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn main() {
    let mode = TranslationMode::from_env();
    let mut config = DirectClientConfig::default();
    if let Ok(url) = std::env::var("WXLIKE_TRANSLATION_SERVER_URL") {
        if !url.trim().is_empty() {
            config.server_url = Some(url);
        }
    }

    let client = DirectTranslationClient::with_config(mode, config);

    // CLI 手动冒烟：显式授予 1 小时 consent（仅本地内存）。
    client
        .grant_consent(now_ms(), Some(60 * 60 * 1000))
        .expect("grant local consent");

    let text = std::env::args().nth(1).unwrap_or_else(|| {
        "Hello, world! This is a direct Hunyuan translation smoke test.".to_string()
    });
    let target = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "zh-CN".to_string());

    let started = std::time::Instant::now();
    match client.translate_now(DirectTranslateRequest {
        text,
        source: None,
        target,
    }) {
        Ok(out) => {
            println!(
                "mode={} provider={} source={} target={} confidence={:.2} elapsed_ms={}",
                out.mode.as_str(),
                out.provider,
                out.source_language,
                out.target_language,
                out.confidence,
                started.elapsed().as_millis()
            );
            println!("translation: {}", out.text);
        }
        Err(error) => {
            // 只输出稳定码 + 静态中文文案 + 内部分类细节（不含原文/token）。
            eprintln!(
                "ERROR code={} message={} detail={}",
                error.code(),
                error.user_message(),
                error.detail()
            );
            std::process::exit(1);
        }
    }
}
