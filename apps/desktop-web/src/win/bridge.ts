/** Tauri host bridge (optional). Everything degrades honestly when not running in Tauri. */
import { getWinCoreClient } from "./service/singleton";
import type { ActionId } from "../shell/core-contract";

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/**
 * 统一经 typed CoreClient 调 platform.* action；宿主不存在或 action 失败返回 null。
 * 旧 raw-IPC `win_control` / `win_state` / `mac_*` 已全部退役，这里不再 invoke 裸命令。
 */
export async function callPlatformAction<T = unknown>(
  action: ActionId,
  params: Record<string, unknown>,
): Promise<T | null> {
  if (!isTauri()) return null;
  try {
    return await getWinCoreClient().call<T>(action, params);
  } catch {
    return null;
  }
}

export type WinAction =
  | "pin"
  | "minimize"
  | "maximize"
  | "close"
  | "fullscreen"
  | "center"
  | "resize"
  | "show"
  | "restore"
  | "state";

/** 窗口动作成功与否（对应后端 `platform.window.control` action 的 data）。 */
export async function winControl(action: WinAction, on = true): Promise<boolean> {
  if (!isTauri()) {
    if (action === "fullscreen") {
      if (document.fullscreenElement) await document.exitFullscreen().catch(() => {});
      else await document.documentElement.requestFullscreen().catch(() => {});
      return true;
    }
    return false;
  }
  const data = await callPlatformAction<{ ok?: boolean }>("platform.window.control", { action, on });
  return Boolean(data && data.ok !== false);
}

export async function winState(): Promise<{
  pinned: boolean;
  maximized: boolean;
  fullscreen: boolean;
  width?: number;
  height?: number;
} | null> {
  if (!isTauri()) return null;
  try {
    return await getWinCoreClient().call("platform.window.control", { action: "state" });
  } catch {
    return null;
  }
}

/** resize/show/restore 的回包（与 Rust win_size::apply_resize 对齐）。 */
export interface WinResizeResult {
  ok: boolean;
  rejected?: boolean;
  reason?: string;
  changed?: boolean;
  logical?: { width: number; height: number };
  physical?: { width: number; height: number };
  scale_factor?: number;
  pinned?: boolean;
  maximized?: boolean;
  fullscreen?: boolean;
  restored_from?: string | null;
}

function winControlFailure(err: unknown): WinResizeResult {
  return {
    ok: false,
    rejected: true,
    reason: err instanceof Error ? err.message : "platform.window.control 被拒绝",
  };
}

/** 逻辑尺寸 resize（非物理像素；Rust 侧按 scale_factor 换算）。 */
export async function winResize(width: number, height: number): Promise<WinResizeResult | null> {
  if (!isTauri()) return null;
  try {
    return await getWinCoreClient().call<WinResizeResult>("platform.window.control", {
      action: "resize",
      width,
      height,
    });
  } catch (err) {
    return winControlFailure(err);
  }
}

/** 显示主窗（幂等；调用方必须先完成 resize 再 show，避免先闪大窗）。 */
export async function winShow(): Promise<boolean> {
  return winControl("show");
}

/** 已登录冷启动恢复：Rust 尊重上次主窗尺寸，紧凑存档回落默认主窗。 */
export async function winRestoreStartup(): Promise<WinResizeResult | null> {
  if (!isTauri()) return null;
  try {
    return await getWinCoreClient().call<WinResizeResult>("platform.window.control", {
      action: "restore",
    });
  } catch (err) {
    return winControlFailure(err);
  }
}

/**
 * @deprecated 待删除（Wave 0 冻结）。
 *
 * 旧实现有两个致命问题：
 * 1. 参数名/结构错误：发的是 `invoke("core_dispatch", { method, payload })`，Rust 要的是
 *    `{ request: CoreRequest }`（action_id/request_id/idempotency_key/params）；
 * 2. `invokeCmd` 用 try/catch 把所有错误吞成 `null`，等于假成功。
 *
 * 现在转调唯一业务出口 `CoreClient.call`（内部走 `newRequest` + `createTauriCore`），
 * 失败抛 `ServiceError`，不再返回 null。**新代码禁止调用本函数**，一律用
 * `win/service` 的 `DesktopAppService` / `CoreClient`；页面迁完后删除本壳。
 */
export async function coreDispatch(method: string, payload: unknown): Promise<unknown> {
  console.warn(
    "[win/bridge] coreDispatch 已废弃（待删除），请改用 win/service 的 DesktopAppService/CoreClient.call；method=",
    method,
  );
  // 废弃壳的 method 是自由字符串；进入 CoreClient 边界时收窄为契约 ActionId。
  return getWinCoreClient().call(method as ActionId, (payload ?? {}) as Record<string, unknown>);
}
