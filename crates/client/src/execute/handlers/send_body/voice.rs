//! 语音消息分支：`kind=voice`，校验 `duration_ms` 与 40 格 `waveform`。

use serde_json::{json, Map, Value};

/// 语音时长上下界（毫秒），与服务端 history 落库口径一致。
const VOICE_DURATION_MIN: u64 = 1;
const VOICE_DURATION_MAX: u64 = 60_000;
/// 波形格数与每格取值范围。
const WAVEFORM_LEN: usize = 40;
const WAVEFORM_MAX: u64 = 100;

/// 本地先按服务端同一口径校验，避免把非法体发到网络再被 400 打回；
/// 权威校验仍在服务端 history handler（非 owner / 非 audio / 越界等）。
pub(super) fn build(
    body: &mut Map<String, Value>,
    params: &Value,
    media_id: Option<&str>,
) -> Result<(), String> {
    let mid = media_id.ok_or_else(|| {
        "MEDIA_ID_REQUIRED: kind=voice 的消息必须携带非空 media_id（先完成 \
         purpose=voice 的 media.upload.complete），不得静默退化为文本"
            .to_string()
    })?;
    let duration = params
        .get("duration_ms")
        .and_then(Value::as_u64)
        .ok_or_else(|| "VOICE_DURATION_REQUIRED: kind=voice 必须带 duration_ms".to_string())?;
    if !(VOICE_DURATION_MIN..=VOICE_DURATION_MAX).contains(&duration) {
        return Err(format!(
            "VOICE_DURATION_OUT_OF_RANGE: duration_ms 必须在 1..=60000，实际 {duration}"
        ));
    }
    let waveform = params
        .get("waveform")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "VOICE_WAVEFORM_REQUIRED: kind=voice 必须带 waveform（40 格 0..100）".to_string()
        })?;
    if waveform.len() != WAVEFORM_LEN {
        return Err(format!(
            "VOICE_WAVEFORM_LENGTH: waveform 必须恰好 40 格，实际 {}",
            waveform.len()
        ));
    }
    if let Some(bad) = waveform
        .iter()
        .find(|v| v.as_u64().is_none_or(|n| n > WAVEFORM_MAX))
    {
        return Err(format!(
            "VOICE_WAVEFORM_VALUE: 波形每格必须是 0..=100 的整数，发现 {bad}"
        ));
    }
    body.insert("kind".to_string(), json!("voice"));
    body.insert("media_id".to_string(), json!(mid));
    body.insert("duration_ms".to_string(), json!(duration));
    body.insert("waveform".to_string(), json!(waveform));
    Ok(())
}
