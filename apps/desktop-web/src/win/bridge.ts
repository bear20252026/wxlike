/** Tauri host bridge (optional). Everything degrades honestly when not running in Tauri. */
import { getWinCoreClient } from "./service/singleton";
import type { ActionId } from "../shell/core-contract";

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

/**
 * `win_control` 统一信封（Rust `CoreReply`，Q-21）：
 * 成功 `{ ok:true, data }`；锁定拒绝/参数错误 `{ ok:false, error:{ code,message } }`。
 */
interface WinControlEnvelope<T = unknown> {
  ok: boolean;
  data?: T;
  error?: { code?: string; message?: string; request_id?: string };
}

export async function winControl(action: WinAction, on = true): Promise<boolean> {
  if (!isTauri()) {
    if (action === "fullscreen") {
      if (document.fullscreenElement) await document.exitFullscreen().catch(() => {});
      else await document.documentElement.requestFullscreen().catch(() => {});
      return true;
    }
    return false;
  }
  const res = await invokeCmd<WinControlEnvelope>("win_control", { action, on });
  return Boolean(res?.ok);
}

export async function winState(): Promise<{ pinned: boolean; maximized: boolean; fullscreen: boolean } | null> {
  return invokeCmd("win_state");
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

/**
 * 解包 `win_control` 信封为调用方既有结果形状：
 * - IPC 失败（invoke 抛错/命令缺失）→ null（由调用方 `?? { ok:false }` 兜底）；
 * - 信封 `ok:false`（锁定 FORBIDDEN / 参数 VALIDATION / 窗口 INTERNAL）→ 归一为
 *   `{ ok:false, rejected:true, reason }`，不抛异常、不伪造成功；
 * - 信封 `ok:true` → 展开 `data`（resize 的 data 自带 `ok/rejected`，原样保留）。
 */
function unwrapWinControl<T extends { ok?: boolean }>(
  res: WinControlEnvelope<T> | null,
): T | null {
  if (!res) return null;
  if (!res.ok) {
    return {
      ok: false,
      rejected: true,
      reason: res.error?.message ?? "win_control 被拒绝",
    } as unknown as T;
  }
  return { ok: true, ...(res.data ?? {}) } as T;
}

/** 逻辑尺寸 resize（非物理像素；Rust 侧按 scale_factor 换算）。 */
export async function winResize(width: number, height: number): Promise<WinResizeResult | null> {
  const res = await invokeCmd<WinControlEnvelope<WinResizeResult>>("win_control", {
    action: "resize",
    width,
    height,
  });
  return unwrapWinControl(res);
}

/** 显示主窗（幂等；调用方必须先完成 resize 再 show，避免先闪大窗）。 */
export async function winShow(): Promise<boolean> {
  const res = await invokeCmd<WinControlEnvelope>("win_control", { action: "show" });
  return Boolean(res?.ok);
}

/** 已登录冷启动恢复：Rust 尊重上次主窗尺寸，紧凑存档回落默认主窗。 */
export async function winRestoreStartup(): Promise<WinResizeResult | null> {
  const res = await invokeCmd<WinControlEnvelope<WinResizeResult>>("win_control", {
    action: "restore",
  });
  return unwrapWinControl(res);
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
