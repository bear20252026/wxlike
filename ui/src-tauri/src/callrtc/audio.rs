//! 音频腿：`audio` feature 下的麦克风采集、Opus 编解码与扬声器播放，
//! 以及无声卡构建时接口不变的空壳 [`AudioSlot`]。

use wxlike_rtc::host::CallHost;

/// 声卡一侧：麦克风采集 + Opus 编解码 + 播放。
///
/// 只在 `audio` feature 下存在。任何一步失败（没设备、格式不支持）都退化成
/// `None` 并打印一行原因——通话本身不能因为没麦克风就起不来。
#[cfg(feature = "audio")]
struct AudioLeg {
    /// 只为持有流（drop 即停采集），不直接读。
    _mic: Option<wxlike_rtc::audio_io::MicStream>,
    speaker: Option<wxlike_rtc::audio_io::SpeakerSink>,
    codec: Option<wxlike_rtc::capture::OpusCodec>,
    rx: std::sync::mpsc::Receiver<Vec<i16>>,
    /// 编码后的帧数，用来判断"麦克风真的在工作"。
    sent: u64,
}

#[cfg(feature = "audio")]
impl AudioLeg {
    fn start() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let mic = match wxlike_rtc::audio_io::MicStream::start(tx) {
            Ok(m) => {
                eprintln!(
                    "[call] 麦克风已开: {} Hz / {} ch",
                    m.device_rate(),
                    m.device_channels()
                );
                Some(m)
            }
            Err(err) => {
                eprintln!("[call] 麦克风不可用，只收不发: {err}");
                None
            }
        };
        let speaker = match wxlike_rtc::audio_io::SpeakerSink::new() {
            Ok(sp) => {
                eprintln!(
                    "[call] 扬声器已开: {} Hz / {} ch",
                    sp.device_rate(),
                    sp.device_channels()
                );
                Some(sp)
            }
            Err(err) => {
                eprintln!("[call] 扬声器不可用，只发不收: {err}");
                None
            }
        };
        let codec = match wxlike_rtc::capture::OpusCodec::new() {
            Ok(c) => Some(c),
            Err(err) => {
                eprintln!("[call] Opus 初始化失败: {err}");
                None
            }
        };
        Self {
            _mic: mic,
            speaker,
            codec,
            rx,
            sent: 0,
        }
    }

    /// 把麦克风攒下的 PCM 帧编码后写进媒体会话。
    fn pump_mic(&mut self, host: &mut CallHost, call_id: &str) {
        // 先把编解码器取出来，避免 `self.sent` 与它的可变借用打架。
        let Some(mut codec) = self.codec.take() else {
            return;
        };
        while let Ok(pcm) = self.rx.try_recv() {
            match codec.encode(&pcm) {
                Ok(bytes) => self.write_frame(host, call_id, &bytes),
                Err(err) => eprintln!("[call] Opus 编码失败: {err}"),
            }
        }
        self.codec = Some(codec);
    }

    /// 一帧编码结果写进会话；还没连上时 `write_audio` 会报错，丢帧即可。
    fn write_frame(&mut self, host: &mut CallHost, call_id: &str, bytes: &[u8]) {
        if host.write_audio(call_id, bytes).is_ok() {
            self.sent += 1;
        }
    }

    /// 对端音频帧 → PCM → 扬声器。
    fn play(&mut self, payload: &[u8]) {
        let (Some(codec), Some(speaker)) = (self.codec.as_mut(), self.speaker.as_mut()) else {
            return;
        };
        match codec.decode(payload) {
            Ok(pcm) => speaker.push(&pcm),
            Err(err) => eprintln!("[call] Opus 解码失败: {err}"),
        }
    }
}

/// 声卡槽位：没有 `audio` 特性时是个空壳，接口不变，调用方不用写 cfg。
pub(super) struct AudioSlot {
    #[cfg(feature = "audio")]
    leg: AudioLeg,
}

impl AudioSlot {
    pub(super) fn start() -> Self {
        Self {
            #[cfg(feature = "audio")]
            leg: AudioLeg::start(),
        }
    }

    pub(super) fn feed(&mut self, host: &mut CallHost) {
        #[cfg(not(feature = "audio"))]
        let _ = host;
        #[cfg(feature = "audio")]
        pump_mics(host, &mut self.leg);
    }

    /// 已编码发出的麦克风帧数（没有声卡的构建恒为 0）。
    pub(super) fn sent(&self) -> u64 {
        #[cfg(not(feature = "audio"))]
        {
            return 0;
        }
        #[cfg(feature = "audio")]
        self.leg.sent
    }

    /// 播放收到的音频；返回播放的帧数。
    pub(super) fn play_all(&mut self, payloads: &[Vec<u8>]) -> u64 {
        #[cfg(not(feature = "audio"))]
        let _ = payloads;
        #[cfg(feature = "audio")]
        for payload in payloads {
            self.leg.play(payload);
        }
        payloads.len() as u64
    }
}

/// mesh 下每人一条会话，麦克风必须喂给每一条——只喂第一条的话，
/// 多人通话里只有一个人能听到你。
#[cfg(feature = "audio")]
fn pump_mics(host: &mut CallHost, audio: &mut AudioLeg) {
    let ids = host.manager().live_calls();
    for id in ids {
        audio.pump_mic(host, &id);
    }
}
