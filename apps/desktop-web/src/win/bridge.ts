/** Tauri host bridge (optional). Everything degrades honestly when not running in Tauri. */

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

/** Demo/real core bridge: kept from the existing desktop-web CoreHandle wiring. */
export async function coreDispatch(method: string, payload: unknown): Promise<unknown> {
  return invokeCmd("core_dispatch", { method, payload });
}
