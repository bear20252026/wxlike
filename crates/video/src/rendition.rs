//! 多分辨率阶梯的纯函数规则：档位生成、带宽选档与 master playlist 拼装。

use super::media::Rendition;

/// 兼容常量：单档时代的高度上限（`width_of` 与老 meta 仍用它）。
pub const TARGET_HEIGHT: u32 = 720;

/// P5 多分辨率阶梯（高度，升序）。源比某档矮时该档不产出——**绝不上采样**。
pub const LADDER: [u32; 3] = [360, 720, 1080];

/// 实际产出的档位：阶梯中 ≤ 源高的项；源比最小档还矮时保留源高（封顶 720）。
///
/// 纯函数，便于在没有 ffmpeg 的环境里验收阶梯规则本身。
pub fn rendition_heights(src_h: u32) -> Vec<u32> {
    let mut out: Vec<u32> = LADDER.iter().copied().filter(|h| *h <= src_h).collect();
    if out.is_empty() {
        out.push(src_h.clamp(16, TARGET_HEIGHT));
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// 选流时最多允许用掉可用带宽的这几成。
///
/// 为什么留两成：`available_bps` 是客户端上一段的**实测**值，用它跑满档必然
/// 卡在下一段的抖动上。留余量这条规则写在 Rust 里（不是 TS/Dart 里），三端
/// 才会选到同一档。
pub const SELECTION_HEADROOM_PCT: u64 = 80;

/// 实测可用带宽 → 本轮可用额度。
pub fn usable_bandwidth(available_bps: u64) -> u64 {
    available_bps.saturating_mul(SELECTION_HEADROOM_PCT) / 100
}

/// 按码率选档：返回**放得下**的最高档；一档都放不下时给最低档
/// （宁可糊一点，也不要黑屏）；空阶梯返回 `None`。
///
/// `renditions` 不必预先排序（内部按高度取最大）。
pub fn select_rendition(renditions: &[Rendition], available_bps: u64) -> Option<&Rendition> {
    let usable = usable_bandwidth(available_bps);
    let fit = renditions
        .iter()
        .filter(|r| r.bandwidth_bps <= usable)
        .max_by_key(|r| r.height);
    fit.or_else(|| renditions.iter().min_by_key(|r| r.height))
}

/// master playlist（`#EXTM3U` + 每档一条 `#EXT-X-STREAM-INF`）。
///
/// 纯函数：格式、升序、BANDWIDTH/RESOLUTION/NAME 的取值都在这里，不需要 ffmpeg
/// 就能断言。入参顺序即输出顺序——调用方（`run_pipeline`）按阶梯升序传进来。
pub fn master_playlist(renditions: &[Rendition]) -> String {
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:3\n");
    for r in renditions {
        out.push_str(&format!(
            "#EXT-X-STREAM-INF:BANDWIDTH={},RESOLUTION={}x{},NAME=\"{}p\"\n{}\n",
            r.bandwidth_bps, r.width, r.height, r.height, r.playlist
        ));
    }
    out
}

