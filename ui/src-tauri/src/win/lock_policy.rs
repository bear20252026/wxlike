//! Q-21 锁定态窗口控制策略（单一实现）。
//!
//! 锁真值复用 [`crate::core_bridge::CoreState::is_locked`]（与 `core_dispatch`
//! 同一份锁状态）；本模块只回答“锁定时该窗口动作是否必须拒绝”，不持有锁状态。
//!
//! 策略为 fail-closed 白名单：仅放行锁屏自身显示 / 只读查询所需动作，其余变更类
//! 动作与未知 action 一律拒绝。

/// 锁定态允许的窗口动作白名单（策略表常量）。
///
/// - `state`：只读窗口快照，锁屏渲染自身需要；
/// - `show`：冷启动主窗 `visible:false`，带口令锁定时锁屏必须 `show` 才可见；
/// - `resize`：锁定态档位为 compact，前端编排 `syncWindowToAuth` 的 startup compact
///   分支严格“先 `resize(440×620)` 再 `show`”（见
///   `apps/desktop-web/src/win/window-size.ts`），不 resize 会以主窗尺寸闪现/错排。
///   窗口尺寸不是安全敏感操作——越权方本就可经 OS 拖拽改大小；锁的目标是阻止
///   篡改应用状态与退出锁，而非禁止改窗口几何；
/// - `center`：仅改变窗口位置，不改变可见性/层级/最大化状态，锁屏居中显示需要。
///
/// 其余动作（`pin`/`minimize`/`maximize`/`zoom`/`fullscreen`/`close`/`restore`
/// 等）会改变层级/可见性/最大化状态或恢复主窗存档，锁定态拒绝；未知 action 同样
/// 拒绝（fail-closed）。
pub(crate) const LOCK_ALLOWED_ACTIONS: &[&str] = &["state", "show", "resize", "center"];

/// 锁定态该 action 是否必须拒绝（fail-closed：不在白名单内即拒绝）。
pub(crate) fn lock_denies(action: &str) -> bool {
    !LOCK_ALLOWED_ACTIONS.contains(&action)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_denies_allowlist_is_fail_closed() {
        // 锁定态放行：锁屏显示与只读所需的 state/show/resize/center。
        for action in ["state", "show", "resize", "center"] {
            assert!(!lock_denies(action), "锁定态应放行锁屏显示所需 action: {action}");
        }
        // 锁定态拒绝：改变层级/可见性/最大化/存档恢复的动作，以及未知 action（fail-closed）。
        for action in [
            "pin", "minimize", "maximize", "zoom", "fullscreen", "close", "restore",
            "max", "unknown-xyz",
        ] {
            assert!(lock_denies(action), "锁定态必须拒绝变更类 action: {action}");
        }
    }
}
