//! SSE 增量解析（纯函数，跨 chunk 安全）与非 SSE 整段 JSON 回退。

use super::error::HunyuanError;

/// SSE 解析结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SseOutcome {
    pub text: String,
    pub detected_language: Option<String>,
    pub error: Option<String>,
    pub blocked: bool,
    pub done: bool,
}

/// 有状态 SSE 解码器：保留跨 chunk 的半行，只抽取
/// `choices[0].delta.content` 增量，`[DONE]`/`finish_reason=stop` 终止。
#[derive(Debug, Default)]
pub struct SseDecoder {
    pending: Vec<u8>,
    text: String,
    detected_language: Option<String>,
    error: Option<String>,
    blocked: bool,
    done: bool,
    saw_data: bool,
}

impl SseDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// 喂入任意长度的响应字节块；可多次调用，半行留在内部缓冲等下一块。
    pub fn feed(&mut self, chunk: &[u8]) {
        self.pending.extend_from_slice(chunk);
        let mut line_start = 0;
        let mut index = 0;
        while index < self.pending.len() {
            if self.pending[index] == b'\n' {
                // 先把完整行拷出，避免与 process_line 的 &mut self 借用冲突。
                let line = self.pending[line_start..index].to_vec();
                self.process_line(&line);
                line_start = index + 1;
            }
            index += 1;
        }
        self.pending.drain(..line_start);
    }

    /// 流结束：处理最后一个没有换行符的行并产出结果。
    pub fn finish(mut self) -> SseOutcome {
        if !self.pending.is_empty() {
            let rest = std::mem::take(&mut self.pending);
            self.process_line(&rest);
        }
        SseOutcome {
            text: self.text,
            detected_language: self.detected_language,
            error: self.error,
            blocked: self.blocked,
            done: self.done,
        }
    }

    /// 是否见过至少一个 `data:` 行（用于区分 SSE 与整段 JSON 回退）。
    pub fn saw_data(&self) -> bool {
        self.saw_data
    }

    fn process_line(&mut self, raw: &[u8]) {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim_end_matches('\r').trim();
        if line.is_empty() || !line.starts_with("data:") {
            return;
        }
        self.saw_data = true;
        let data = line[5..].trim_start();
        if data == "[DONE]" {
            self.done = true;
            return;
        }
        let payload: serde_json::Value = match serde_json::from_str(data) {
            Ok(value) => value,
            Err(_) => return, // 与脚本一致：坏 data 行跳过，不中断流
        };
        if payload.get("error").is_some() {
            if self.error.is_none() {
                // 只保留静态分类，不把上游 error.message 透传（可能含正文片段）。
                self.error = Some("upstream reported an error".to_string());
            }
            return;
        }
        if let Some(detected) = payload.get("detected_language") {
            let code = detected.as_str().map(str::to_owned).or_else(|| {
                detected
                    .get("code")
                    .and_then(|c| c.as_str())
                    .map(str::to_owned)
            });
            if let Some(code) = code {
                if self.detected_language.is_none() {
                    self.detected_language = Some(code);
                }
            }
        }
        let choice = payload
            .get("choices")
            .and_then(|choices| choices.as_array())
            .and_then(|choices| choices.first());
        if let Some(choice) = choice {
            if let Some(content) = choice
                .get("delta")
                .and_then(|delta| delta.get("content"))
                .and_then(|content| content.as_str())
            {
                self.text.push_str(content);
            }
            match choice
                .get("finish_reason")
                .and_then(|reason| reason.as_str())
            {
                Some("stop") => self.done = true,
                Some("error") if self.error.is_none() => {
                    self.error = Some("upstream finish_reason=error".to_string());
                }
                Some("content_filter") => self.blocked = true,
                _ => {}
            }
        }
    }
}

/// 非 SSE 的整段 JSON 回退：`translated_text` / `translation`。
pub(super) fn parse_json_body(body: &[u8]) -> Result<SseOutcome, HunyuanError> {
    let payload: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| HunyuanError::bad_response())?;
    if payload.get("error").is_some() {
        return Err(HunyuanError::upstream_error());
    }
    let text = payload
        .get("translated_text")
        .or_else(|| payload.get("translation"))
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let detected_language = payload.get("detected_language").and_then(|detected| {
        detected.as_str().map(str::to_owned).or_else(|| {
            detected
                .get("code")
                .and_then(|c| c.as_str())
                .map(str::to_owned)
        })
    });
    Ok(SseOutcome {
        text,
        detected_language,
        ..SseOutcome::default()
    })
}
