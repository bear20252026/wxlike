/**
 * 平台判定与宿主调用（macOS / Windows / 纯 Web 共用一套）。契约见 docs/ui-v5-macos-spec.md。
 *
 * 判定顺序：
 *   1) 宿主在窗口创建时通过 init script 注入 window.__WXLIKE_PLATFORM（Rust 侧 cfg!(target_os)）；
 *   2) 兜底看 UA；
 *   3) 纯浏览器环境返回 "web"。
 * 页面层不许再写 `navigator.platform.includes("Mac")` 这类散装判断，一律用这里导出的常量。
 */

export type Platform = "macos" | "windows" | "web";

declare global {
  interface Window {
    __WXLIKE_PLATFORM?: string;
  }
}

function detect(): Platform {
  if (typeof window === "undefined") return "web";
  const host = window.__WXLIKE_PLATFORM;
  const inHost = "__TAURI_INTERNALS__" in window;
  if (host === "macos") return "macos";
  if (host === "windows") return "windows";
  if (!inHost) {
    const ua = navigator.userAgent || "";
    return /Mac OS X|Macintosh/i.test(ua) ? "macos" : "web";
  }
  const ua = navigator.userAgent || "";
  if (/Mac OS X|Macintosh/i.test(ua)) return "macos";
  if (/Windows/i.test(ua)) return "windows";
  return "web";
}

export const PLATFORM: Platform = detect();
export const isMac = PLATFORM === "macos";
export const isWindows = PLATFORM === "windows";
export const isWeb = PLATFORM === "web";

/** 是否运行在 Tauri 宿主里（纯浏览器预览时为 false，所有宿主能力必须优雅降级）。 */
export const isHost: boolean =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** 修饰键的展示符号：macOS 用 ⌘ / ⌥，Windows 用 Ctrl / Alt。 */
export const modKey = isMac ? "⌘" : "Ctrl";
export const modKeyAlt = isMac ? "⌥" : "Alt";

/** 标题栏左侧为 traffic lights 预留的宽度（CSS px）。Windows/Web 为 0。 */
export const titlebarInset = isMac ? 78 : 0;

/**
 * 菜单/快捷键展示名。页面里任何按键文案都必须走这里，禁止手写 "Ctrl+,"。
 * key 是动作 id，值是各平台展示串。
 */
export const MENU_LABELS: Record<string, string> = {
  preferences: isMac ? "⌘," : "Ctrl+,",
  new_chat: isMac ? "⌘N" : "Ctrl+N",
  find: isMac ? "⌘F" : "Ctrl+F",
  close_window: isMac ? "⌘W" : "Ctrl+W",
  minimize: isMac ? "⌘M" : "Ctrl+M",
  fullscreen: isMac ? "⌃⌘F" : "F11",
  quit: isMac ? "⌘Q" : "Alt+F4",
  hide: isMac ? "⌘H" : "",
  send: isMac ? "↩" : "Enter",
  newline: isMac ? "⇧↩" : "Shift+Enter",
  cancel: isMac ? "Esc" : "Esc",
  dismiss: isMac ? "⌘." : "Esc",
};

/** 调宿主命令；宿主不可用或命令不存在时返回 null（调用方必须能接受 null）。 */
export async function invokeHost<T = unknown>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T | null> {
  if (!isHost) return null;
  try {
    const mod = await import("@tauri-apps/api/core");
    const invoke = mod.invoke as (c: string, a?: Record<string, unknown>) => Promise<unknown>;
    return (await invoke(cmd, args)) as T;
  } catch {
    return null;
  }
}

/** 订阅宿主事件，返回解绑函数；宿主不可用时返回空解绑。 */
export async function onHostEvent(
  name: string,
  cb: (payload: unknown) => void,
): Promise<() => void> {
  if (!isHost) return () => {};
  try {
    const mod = await import("@tauri-apps/api/event");
    const un = await mod.listen(name, (e) => cb(e.payload));
    return un;
  } catch {
    return () => {};
  }
}
