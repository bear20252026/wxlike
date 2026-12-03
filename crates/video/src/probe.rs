//! ffprobe 输出模型（只保留消费到的字段）与宽高/编码查询。

use anyhow::Context as _;
use serde::Deserialize;

use super::rendition::TARGET_HEIGHT;

#[derive(Deserialize)]
pub struct Probe {
    pub format: ProbeFormat,
    #[serde(default)]
    pub streams: Vec<ProbeStream>,
}

#[derive(Deserialize)]
pub struct ProbeFormat {
    pub duration: Option<String>,
}

#[derive(Deserialize)]
pub struct ProbeStream {
    #[serde(default, rename = "codec_type")]
    pub codec_type: Option<String>,
    #[serde(default, rename = "codec_name")]
    pub codec_name: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

impl Probe {
    pub fn duration_ms(&self) -> anyhow::Result<u32> {
        let secs: f64 = self
            .format
            .duration
            .as_deref()
            .and_then(|d| d.parse().ok())
            .context("ffprobe reported no duration")?;
        anyhow::ensure!(secs > 0.0, "non-positive duration");
        Ok((secs * 1000.0).round() as u32)
    }

    pub fn video(&self) -> Option<&ProbeStream> {
        self.streams
            .iter()
            .find(|s| s.codec_type.as_deref() == Some("video"))
    }

    pub fn video_size(&self) -> (u32, u32) {
        match self.video() {
            Some(s) => (s.width.unwrap_or(0), s.height.unwrap_or(0)),
            None => (0, 0),
        }
    }

    /// 目标高度下的输出宽度（`-2:{h}` 的等价计算：保比例、取偶）。
    pub fn width_at(&self, target_h: u32) -> u32 {
        let (w, h) = self.video_size();
        if w == 0 || h == 0 || target_h == 0 {
            return 0;
        }
        ((u64::from(w) * u64::from(target_h) + u64::from(h) / 2) / u64::from(h)) as u32 & !1
    }

    /// 兼容单档时代的签名：按 `TARGET_HEIGHT` 封顶后的宽度。
    pub fn width_of(&self, _scale: &str) -> u32 {
        let (_w, h) = self.video_size();
        self.width_at(h.clamp(16, TARGET_HEIGHT))
    }

    pub fn video_codec(&self) -> String {
        self.video()
            .and_then(|s| s.codec_name.clone())
            .unwrap_or_default()
    }

    pub fn audio_codec(&self) -> String {
        self.streams
            .iter()
            .find(|s| s.codec_type.as_deref() == Some("audio"))
            .and_then(|s| s.codec_name.clone())
            .unwrap_or_default()
    }
}

