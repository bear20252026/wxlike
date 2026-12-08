/** Tauri host bridge (optional). Everything degrades honestly when not running in Tauri. */
import { getWinCoreClient } from "./service/singleton";

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

async function invokeCmd<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T | null> {
  if (!isTauri()) return null;
  try {
    const mod = await import("@tauri-apps/api/core");
    const invoke = mod.invoke as Invoke;
    return (await invoke(cmd, args)) as T;
  } catch {
    return null;
  }
}

export type WinAction = "pin" | "minimize" | "maximize" | "close" | "fullscreen" | "center";

export async function winControl(action: WinAction, on = true): Promise<boolean> {
  if (!isTauri()) {
    if (action === "fullscreen") {
      if (document.fullscreenElement) await document.exitFullscreen().catch(() => {});
      else await document.documentElement.requestFullscreen().catch(() => {});
      return true;
    }
    return false;
  }
  const res = await invokeCmd<{ ok: boolean }>("win_control", { action, on });
  return Boolean(res?.ok);
}

export async function winState(): Promise<{ pinned: boolean; maximized: boolean; fullscreen: boolean } | null> {
  return invokeCmd("win_state");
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
  return getWinCoreClient().call(method, (payload ?? {}) as Record<string, unknown>);
}
