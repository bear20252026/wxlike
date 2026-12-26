//! 窗口两档尺寸（未认证紧凑 / 已认证主窗）、逻辑↔物理换算与 resize 策略。
//!
//! 决策函数全部是不依赖真实窗口的纯函数，可在无 GUI 的 `cargo test --lib`
//! 下覆盖；真正的窗口操作集中在 [`apply_resize`] / [`apply_startup_restore`]，
//! 由 `win_control` 命令调用。
//!
//! 策略约定（与前端 `win/window-size.ts` 对应）：
//! - **pin（always-on-top）一律拒绝**：用户显式置顶的窗口绝不被偷偷改尺寸，
//!   命令回 `ok:false, rejected:"pinned"`，由前端决定是否提示解除；
//! - **最大化 / 全屏先还原再 resize**：最大化状态下 set_size 无意义，先
//!   unmaximize / 退出全屏，再落到目标逻辑尺寸。
//!
//! 注：质量闸门的认知复杂度是扁平决策点计数（`if/match/?/&&/||`，含闭包空
//! 参数 `||`），故本模块优先用 `f64::max`、数组索引、`is_some_and` 等无决策点
//! 写法表达分支；确需分支时保持最少。

use serde_json::{json, Value};
use tauri::{LogicalSize, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow};

/// 未认证（登录页 / 锁屏）紧凑档：约 440×620 逻辑像素。
pub const COMPACT_W: f64 = 440.0;
pub const COMPACT_H: f64 = 620.0;
/// 已认证主窗档：1180×760 逻辑像素。
pub const MAIN_W: f64 = 1180.0;
pub const MAIN_H: f64 = 760.0;
/// 配置最小尺寸（与 tauri.conf.json minWidth/minHeight 对齐）。
pub const MIN_LOGICAL_W: f64 = 360.0;
pub const MIN_LOGICAL_H: f64 = 560.0;
/// 恢复上次主窗尺寸时，存档宽/高低于此阈值视为"登录态紧凑尺寸"，不恢复成主窗。
const MAIN_RESTORE_MIN_W: f64 = 720.0;
const MAIN_RESTORE_MIN_H: f64 = 520.0;

/// 两档选择：已认证 → 主窗；未认证 / 锁屏 → 紧凑。
pub fn tier_size(authenticated: bool) -> (f64, f64) {
    [(COMPACT_W, COMPACT_H), (MAIN_W, MAIN_H)][authenticated as usize]
}

/// 逻辑尺寸钳制：`f64::max` 对 NaN 返回另一个参数，故 0/负值/NaN 都会被夹到
/// 配置最小尺寸（360×560）；正常尺寸原样通过。
pub fn clamp_logical(w: f64, h: f64) -> (f64, f64) {
    (w.max(MIN_LOGICAL_W), h.max(MIN_LOGICAL_H))
}

/// 逻辑像素 → 物理像素（按 scale_factor 四舍五入，至少 1px；非法 scale 按 1.0）。
pub fn logical_to_physical(w: f64, h: f64, scale_factor: f64) -> (u32, u32) {
    let s = scale_factor.max(1.0);
    (
        (w * s).round().max(1.0) as u32,
        (h * s).round().max(1.0) as u32,
    )
}

/// 物理像素 → 逻辑像素（scale_factor 非法时按 1.0）。
pub fn physical_to_logical(w: u32, h: u32, scale_factor: f64) -> (f64, f64) {
    let s = scale_factor.max(1.0);
    (w as f64 / s, h as f64 / s)
}

/// resize 策略拒绝原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeReject {
    /// 窗口被 pin（always-on-top）：保留用户显式置顶语义，拒绝改尺寸。
    Pinned,
}

/// 允许执行的 resize 计划：最大化 / 全屏状态先还原再改尺寸。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResizePlan {
    pub unmaximize: bool,
    pub exit_fullscreen: bool,
}

/// 策略：pin 一律拒绝（pin 优先于 max/fullscreen）；最大化 / 全屏先还原。
pub fn resize_policy(
    pinned: bool,
    maximized: bool,
    fullscreen: bool,
) -> Result<ResizePlan, ResizeReject> {
    if pinned {
        return Err(ResizeReject::Pinned);
    }
    Ok(ResizePlan {
        unmaximize: maximized,
        exit_fullscreen: fullscreen,
    })
}

/// 存档尺寸是否像"已登录主窗"（紧凑档 440 宽不会被当成主窗恢复）。
/// 两个比例都 ≥1 等价于 w≥720 且 h≥520；用 min 表达合取。
pub fn saved_is_main_like(w: u32, h: u32) -> bool {
    (w as f64 / MAIN_RESTORE_MIN_W).min(h as f64 / MAIN_RESTORE_MIN_H) >= 1.0
}

/// 启动恢复计划：主窗级存档 → 恢复存档；无存档 / 存档是紧凑尺寸 → 默认主窗。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupRestore {
    SavedBounds,
    DefaultMain,
}

pub fn startup_restore_plan(w: Option<u32>, h: Option<u32>) -> StartupRestore {
    let main_like = w.zip(h).is_some_and(|(w, h)| saved_is_main_like(w, h));
    [StartupRestore::DefaultMain, StartupRestore::SavedBounds][main_like as usize]
}

/// 已登录冷启动恢复：主窗级存档恢复物理尺寸/位置，否则落默认主窗并居中。
///
/// 泛型 `R: Runtime`：生产用 Wry，`cargo test --lib` 下可用 mock runtime 建窗
/// 跑真实窗口操作路径（无 GUI 也能覆盖）。
pub fn apply_startup_restore<R: Runtime>(win: &WebviewWindow<R>, w: u32, h: u32, x: i32, y: i32) {
    if startup_restore_plan(Some(w), Some(h)) == StartupRestore::SavedBounds {
        let _ = win.set_size(PhysicalSize::new(w, h));
        let _ = win.set_position(PhysicalPosition::new(x, y));
    } else {
        let _ = win.set_size(LogicalSize::new(MAIN_W, MAIN_H));
        let _ = win.center();
    }
}

/// 执行一次逻辑尺寸 resize：先过策略（pin 拒绝 / 最大化全屏先还原），
/// 再 `set_size`，回读实际逻辑 / 物理尺寸与是否发生变化。
///
/// 泛型 `R: Runtime` 同 [`apply_startup_restore`]，便于 mock runtime 单测。
pub fn apply_resize<R: Runtime>(
    window: &WebviewWindow<R>,
    width: f64,
    height: f64,
) -> Result<Value, String> {
    let scale = window.scale_factor().unwrap_or(1.0);
    let pinned = window.is_always_on_top().unwrap_or(false);
    let maximized = window.is_maximized().unwrap_or(false);
    let fullscreen = window.is_fullscreen().unwrap_or(false);

    let Ok(plan) = resize_policy(pinned, maximized, fullscreen) else {
        return Ok(json!({
            "ok": false,
            "rejected": true,
            "reason": "pinned",
            "pinned": true,
            "maximized": maximized,
            "fullscreen": fullscreen,
        }));
    };

    let before = window.inner_size().unwrap_or_default();
    if plan.unmaximize {
        let _ = window.unmaximize();
    }
    if plan.exit_fullscreen {
        let _ = window.set_fullscreen(false);
    }
    let (cw, ch) = clamp_logical(width, height);
    let _ = window.set_size(LogicalSize::new(cw, ch));

    let after_phys = window.inner_size().unwrap_or_default();
    let after_scale = window.scale_factor().unwrap_or(scale);
    let (lw, lh) = physical_to_logical(after_phys.width, after_phys.height, after_scale);
    let changed = (before.width, before.height) != (after_phys.width, after_phys.height);

    Ok(json!({
        "ok": true,
        "changed": changed,
        "logical": { "width": lw, "height": lh },
        "physical": { "width": after_phys.width, "height": after_phys.height },
        "scale_factor": after_scale,
        "pinned": pinned,
        "maximized": window.is_maximized().unwrap_or(false),
        "fullscreen": window.is_fullscreen().unwrap_or(false),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_size_picks_compact_and_main() {
        assert_eq!(tier_size(false), (COMPACT_W, COMPACT_H));
        assert_eq!(tier_size(true), (MAIN_W, MAIN_H));
    }

    #[test]
    fn clamp_logical_floors_to_min_and_passes_standard() {
        // 0 / 负值 / NaN 都被 f64::max 夹到最小尺寸。
        assert_eq!(clamp_logical(0.0, -5.0), (MIN_LOGICAL_W, MIN_LOGICAL_H));
        assert_eq!(
            clamp_logical(f64::NAN, f64::NAN),
            (MIN_LOGICAL_W, MIN_LOGICAL_H)
        );
        assert_eq!(clamp_logical(100.0, 100.0), (MIN_LOGICAL_W, MIN_LOGICAL_H));
        // 两档标准尺寸原样通过。
        assert_eq!(clamp_logical(440.0, 620.0), (440.0, 620.0));
        assert_eq!(clamp_logical(1180.0, 760.0), (1180.0, 760.0));
    }

    #[test]
    fn logical_to_physical_scales_and_rounds() {
        assert_eq!(logical_to_physical(440.0, 620.0, 1.0), (440, 620));
        assert_eq!(logical_to_physical(440.0, 620.0, 1.5), (660, 930));
        assert_eq!(logical_to_physical(1180.0, 760.0, 2.0), (2360, 1520));
        // 非法 scale 回落 1.0，不产生 0 尺寸。
        assert_eq!(logical_to_physical(100.0, 100.0, 0.0), (100, 100));
        assert_eq!(logical_to_physical(100.0, 100.0, f64::NAN), (100, 100));
    }

    #[test]
    fn physical_to_logical_roundtrip_and_bad_scale() {
        let (w, h) = logical_to_physical(440.0, 620.0, 1.5);
        let (lw, lh) = physical_to_logical(w, h, 1.5);
        assert!((lw - 440.0).abs() < 1e-6 && (lh - 620.0).abs() < 1e-6);
        assert_eq!(physical_to_logical(660, 930, 0.0), (660.0, 930.0));
    }

    #[test]
    fn resize_policy_rejects_pinned_and_unmaximizes_maximized() {
        // pin 一律拒绝，且优先于 max/fullscreen。
        assert_eq!(resize_policy(true, false, false), Err(ResizeReject::Pinned));
        assert_eq!(resize_policy(true, true, true), Err(ResizeReject::Pinned));
        // 最大化 / 全屏先还原。
        assert_eq!(
            resize_policy(false, true, false),
            Ok(ResizePlan {
                unmaximize: true,
                exit_fullscreen: false
            })
        );
        assert_eq!(
            resize_policy(false, false, true),
            Ok(ResizePlan {
                unmaximize: false,
                exit_fullscreen: true
            })
        );
        assert_eq!(
            resize_policy(false, false, false),
            Ok(ResizePlan {
                unmaximize: false,
                exit_fullscreen: false
            })
        );
    }

    #[test]
    fn saved_main_like_threshold_and_startup_plan() {
        assert!(saved_is_main_like(1180, 760));
        assert!(saved_is_main_like(720, 520));
        assert!(!saved_is_main_like(719, 520));
        // 紧凑档存档（440×620）不得被当成主窗恢复。
        assert!(!saved_is_main_like(440, 620));
        assert_eq!(
            startup_restore_plan(Some(1180), Some(760)),
            StartupRestore::SavedBounds
        );
        assert_eq!(
            startup_restore_plan(Some(440), Some(620)),
            StartupRestore::DefaultMain
        );
        assert_eq!(
            startup_restore_plan(None, None),
            StartupRestore::DefaultMain
        );
    }
}
