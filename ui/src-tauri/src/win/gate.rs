//! Q-21 `win_control` 命令闸门与信封编排。
//!
//! 职责：锁闸门（[`win_control_gate`]）→ 入参校验 → 内层窗口操作
//! （[`win_control_inner`]）→ 统一 [`CoreReply`] 信封。锁动作策略本身在
//! [`super::lock_policy`]，本模块不复制第二份判断。
//!
//! 拆成直线小函数后，命令壳（`win.rs` 的 `#[tauri::command]`）只负责注册与转发，
//! 认知复杂度集中在各单一职责函数内。

use serde_json::{json, Value};
use tauri::{AppHandle, Runtime, WebviewWindow};

use crate::core_bridge::{CoreReply, CoreState};
use crate::win_size;

use super::{restore, save};
use super::lock_policy::lock_denies;

/// `win_control` 信封里的稳定 request_id（该命令无请求信封，用命令名占位）。
pub(crate) const REQUEST_ID: &str = "win_control";

/// 允许的 action 白名单（解锁态入参校验用；锁定态由 [`win_control_gate`] 先拦）。
const KNOWN_ACTIONS: &[&str] = &[
    "state",
    "pin",
    "minimize",
    "maximize",
    "zoom",
    "close",
    "fullscreen",
    "resize",
    "show",
    "restore",
    "center",
];

/// 锁定态闸门：返回 `Err(CoreReply)` 表示必须直接拒绝（与 `core_dispatch` 同一
/// `FORBIDDEN` 信封/错误码）；`Ok(())` 表示放行进入窗口操作。
pub(crate) fn win_control_gate(core: &CoreState, action: &str) -> Result<(), CoreReply> {
    match (core.is_locked(), lock_denies(action)) {
        (true, true) => Err(CoreReply::error(
            "FORBIDDEN",
            format!("应用已锁定，窗口控制动作 `{action}` 被拒绝（解锁后可用）"),
            REQUEST_ID,
        )),
        _ => Ok(()),
    }
}

/// 窗口当前状态快照（成功回执与 `state` 只读查询共用同一形状）。
fn window_snapshot<R: Runtime>(window: &WebviewWindow<R>) -> Value {
    let size = window.inner_size().unwrap_or_default();
    json!({
        "pinned": window.is_always_on_top().unwrap_or(false),
        "maximized": window.is_maximized().unwrap_or(false),
        "fullscreen": window.is_fullscreen().unwrap_or(false),
        "w": size.width,
        "h": size.height,
    })
}

/// 窗口操作内层：不做锁判定（锁闸门在命令层），只执行真实窗口 API。
/// 泛型 `R: Runtime` 以便 `cargo test --lib` 用 mock runtime 建窗覆盖成功路径。
pub(crate) fn win_control_inner<R: Runtime>(
    app: &AppHandle<R>,
    window: &WebviewWindow<R>,
    action: &str,
    on: Option<bool>,
    width: Option<f64>,
    height: Option<f64>,
) -> Result<Value, String> {
    let on = on.unwrap_or(true);
    match action {
        "state" => Ok(window_snapshot(window)),
        "pin" => {
            // macOS 标题栏由系统 traffic lights 接管，无置顶按钮语义：静默成功。
            #[cfg(target_os = "macos")]
            {
                let _ = on;
            }
            #[cfg(not(target_os = "macos"))]
            window.set_always_on_top(on).map_err(|e| e.to_string())?;
            Ok(window_snapshot(window))
        }
        "minimize" => {
            window.minimize().map_err(|e| e.to_string())?;
            Ok(window_snapshot(window))
        }
        // macOS：maximize 与 zoom 都走原生 zoom（tao 在 macOS 把 maximize/unmaximize
        // 映射到 NSWindow zoom:）；Windows 保持最大化/还原切换。
        "maximize" | "zoom" => {
            let toggled = if window.is_maximized().unwrap_or(false) {
                window.unmaximize()
            } else {
                window.maximize()
            };
            toggled.map_err(|e| e.to_string())?;
            Ok(window_snapshot(window))
        }
        "close" => {
            save(app);
            window.close().map_err(|e| e.to_string())?;
            Ok(json!({ "closed": true }))
        }
        "fullscreen" => {
            let target = !window.is_fullscreen().unwrap_or(false);
            window.set_fullscreen(target).map_err(|e| e.to_string())?;
            Ok(window_snapshot(window))
        }
        // 逻辑尺寸 resize（注意 DPI scale_factor，换算与策略见 win_size）；
        // pin 时返回 ok:false/rejected，绝不偷偷改置顶窗口。
        "resize" => {
            let (Some(w), Some(h)) = (width, height) else {
                return Err("resize 缺少 width/height（逻辑像素）".to_string());
            };
            win_size::apply_resize(window, w, h)
        }
        "show" => {
            let _ = window.show();
            Ok(window_snapshot(window))
        }
        // 已登录启动恢复：尊重上次主窗尺寸；未登录由前端走 resize 紧凑档。
        "restore" => {
            restore(app);
            Ok(window_snapshot(window))
        }
        "center" => {
            window.center().map_err(|e| e.to_string())?;
            Ok(window_snapshot(window))
        }
        other => Err(format!("unknown window action: {other}")),
    }
}

/// 命令编排：锁闸门 → 入参校验 → 内层执行 → 统一信封。
///
/// 本函数只做顺序编排；锁策略在 [`win_control_gate`] / [`lock_policy`]，
/// 窗口 API 在内层，错误码在各返回点显式给出，避免把分支与信封拼装混在一个函数里。
pub(crate) fn dispatch(
    core: &CoreState,
    app: &AppHandle,
    window: &WebviewWindow,
    action: &str,
    on: Option<bool>,
    width: Option<f64>,
    height: Option<f64>,
) -> CoreReply {
    if let Err(reply) = win_control_gate(core, action) {
        return reply;
    }
    // resize 必须同时给宽高；`zip` 在任一为 None 时即为 None，避免 &&/|| 堆叠。
    if action == "resize" && width.zip(height).is_none() {
        return CoreReply::error(
            "VALIDATION",
            "resize 缺少 width/height（逻辑像素）".to_string(),
            REQUEST_ID,
        );
    }
    if !KNOWN_ACTIONS.contains(&action) {
        return CoreReply::error(
            "VALIDATION",
            format!("unknown window action: {action}"),
            REQUEST_ID,
        );
    }
    win_control_inner(app, window, action, on, width, height)
        .map(CoreReply::ok)
        .unwrap_or_else(|message| CoreReply::error("INTERNAL", message, REQUEST_ID))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_bridge::CoreState;
    use serde_json::Value;
    use tauri::test::{mock_app, MockRuntime};

    fn build_mock_window(handle: &AppHandle<MockRuntime>) -> WebviewWindow<MockRuntime> {
        tauri::WebviewWindowBuilder::new(
            handle,
            "main",
            tauri::WebviewUrl::App("win.html".into()),
        )
        .build()
        .expect("mock main window")
    }

    fn reply_json(reply: &CoreReply) -> Value {
        serde_json::to_value(reply).expect("CoreReply serializes")
    }

    #[test]
    fn locked_close_gate_returns_stable_forbidden_envelope() {
        let core = CoreState::new();
        core.set_locked_for_test(true);

        // close 会隐藏/关闭窗口，锁定态必须拒绝并走稳定 CoreReply 信封。
        let reply = win_control_gate(&core, "close").expect_err("锁定态 close 必须被拒");
        let v = reply_json(&reply);
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"]["code"], "FORBIDDEN");
        assert_eq!(v["error"]["request_id"], REQUEST_ID);
        assert!(
            v["error"]["message"].as_str().unwrap_or("").contains("锁定"),
            "拒绝消息应说明锁定原因: {v}"
        );
    }

    #[test]
    fn locked_show_resize_center_pass_gate_and_inner() {
        let core = CoreState::new();
        core.set_locked_for_test(true);

        // 锁屏自身显示所需动作在闸门层放行（含只读 state）。
        for action in ["show", "resize", "center", "state"] {
            assert!(win_control_gate(&core, action).is_ok(), "锁定态应放行 {action}");
        }

        // mock runtime 覆盖放行后的真实窗口操作（无 GUI）。
        let app = mock_app();
        let handle = app.handle().clone();
        let window = build_mock_window(&handle);

        let show = win_control_inner::<MockRuntime>(&handle, &window, "show", None, None, None)
            .expect("锁定态 show 内层应成功");
        assert!(show.get("maximized").is_some());

        // 冷启动带口令：锁定 compact 档先 resize(440×620) 再 show，resize 必须可用。
        let resize = win_control_inner::<MockRuntime>(
            &handle,
            &window,
            "resize",
            None,
            Some(440.0),
            Some(620.0),
        )
        .expect("锁定态 compact resize 内层应成功");
        assert_eq!(resize["ok"], true);

        let center = win_control_inner::<MockRuntime>(&handle, &window, "center", None, None, None)
            .expect("锁定态 center 内层应成功");
        assert!(center.get("w").is_some());
    }

    #[test]
    fn locked_state_is_readable_and_unlocked_gate_passes() {
        let locked = CoreState::new();
        locked.set_locked_for_test(true);
        // 锁定态 state 只读查询放行。
        assert!(win_control_gate(&locked, "state").is_ok());

        let unlocked = CoreState::new();
        // 解锁态变更类 action 放行（进入真实窗口操作）。
        assert!(win_control_gate(&unlocked, "resize").is_ok());
        assert!(win_control_gate(&unlocked, "show").is_ok());
        assert!(win_control_gate(&unlocked, "state").is_ok());
    }

    #[test]
    fn locked_unknown_action_fails_closed() {
        let core = CoreState::new();
        core.set_locked_for_test(true);
        let reply = win_control_gate(&core, "bogus-action").expect_err("未知 action 锁定态也必须拒绝");
        assert_eq!(reply_json(&reply)["error"]["code"], "FORBIDDEN");
    }

    #[test]
    fn unlocked_state_and_resize_succeed_through_inner() {
        // mock runtime 建窗：不起真实 GUI，覆盖解锁态成功路径（state 只读 + resize）。
        let app = mock_app();
        let handle = app.handle().clone();
        let window = build_mock_window(&handle);

        let state = win_control_inner::<MockRuntime>(&handle, &window, "state", None, None, None)
            .expect("解锁态 state 应成功");
        assert_eq!(state["pinned"], false);
        assert!(state.get("w").is_some() && state.get("h").is_some());

        let resize = win_control_inner::<MockRuntime>(
            &handle,
            &window,
            "resize",
            None,
            Some(800.0),
            Some(600.0),
        )
        .expect("解锁态 resize 应成功");
        assert_eq!(resize["ok"], true);
    }

    #[test]
    fn locked_state_inner_returns_snapshot_when_gate_allows() {
        // 闸门放行 state 后，内层返回窗口快照（锁屏可据此渲染）。
        let app = mock_app();
        let handle = app.handle().clone();
        let window = build_mock_window(&handle);
        let snapshot = win_control_inner::<MockRuntime>(&handle, &window, "state", None, None, None)
            .expect("state 内层应返回快照");
        assert!(snapshot.get("maximized").is_some());
        assert!(snapshot.get("fullscreen").is_some());
    }
}
