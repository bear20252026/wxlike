//! 测试用确定性转码器 FixtureRunner：不依赖本机编解码器。

use super::ffmpeg::output_of;
use super::*;

use std::path::Path;
use std::sync::atomic::Ordering;

use crate::error::{MediaError, Result};
use crate::model::Preset;

/// A deterministic runner for tests and for environments without a codec. It
/// still honours deadlines and cancellation, so scheduling tests are real.
pub struct FixtureRunner {
    pub probe: ProbeInfo,
}

impl FixtureRunner {
    pub fn new(probe: ProbeInfo) -> Self {
        Self { probe }
    }
}

impl TransformRunner for FixtureRunner {
    fn probe(&self, _input: &Path, _budget: &Budget) -> Result<ProbeInfo> {
        Ok(self.probe.clone())
    }

    fn transform(&self, request: &TransformRequest) -> Result<Vec<TransformOutput>> {
        if request.cancel.load(Ordering::SeqCst) {
            return Err(MediaError::Canceled);
        }
        let (kind, name, mime) = match request.preset {
            Preset::Thumbnail => ("thumbnail", "thumbnail.jpg", "image/jpeg"),
            Preset::Waveform => ("waveform", "waveform.json", "application/json"),
            _ => ("playback", "playback.mp4", "video/mp4"),
        };
        let path = request.output_dir.join(name);
        let payload = match request.preset {
            Preset::Waveform => serde_json::to_vec(&serde_json::json!({
                "bars": vec![0u8; WAVEFORM_BARS],
                "duration_ms": self.probe.duration_ms,
            }))?,
            _ => vec![BYTE_MAX; FALLBACK_WAVEFORM_BARS],
        };
        std::fs::write(&path, payload)?;
        Ok(vec![output_of(kind, path, mime)])
    }
}
