import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { isHost, isMac } from "./platform";
import { callPlatformAction } from "./bridge";
import { isDemoMode } from "./demo";
import { getDesktopAppService, type DesktopAppService } from "./service";

export type ThemeMode = "system" | "light" | "dark";
const KEY = "wx.theme";

/** 主题偏好写失败时 ThemeProvider 回滚并广播该事件，设置页监听后 toast 提示。 */
export const THEME_PERSIST_ERROR_EVENT = "wx:theme-persist-error";

/**
 * 测试注入：让 ThemeProvider 走 fake DesktopAppService；
 * 生产留空，走进程单例（main.tsx 中 ThemeProvider 在 DesktopAppServiceProvider 之外，
 * 无法用 React context 取服务，故用模块级单例/注入）。
 */
let themeServiceOverride: DesktopAppService | null = null;
export function __setThemeServiceForTest(service: DesktopAppService | null): void {
  themeServiceOverride = service;
}
function themeService(): DesktopAppService {
  return themeServiceOverride ?? getDesktopAppService();
}

function systemTheme(): "light" | "dark" {
  if (typeof window === "undefined" || !window.matchMedia) return "light";
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

function forced(): ThemeMode | null {
  if (typeof window === "undefined") return null;
  const q = new URLSearchParams(window.location.search).get("theme");
  if (q === "light" || q === "dark" || q === "system") return q;
  return null;
}

export function readThemeMode(): ThemeMode {
  if (typeof window === "undefined") return "system";
  const f = forced();
  if (f) return f;
  const v = window.localStorage.getItem(KEY);
  return v === "light" || v === "dark" || v === "system" ? v : "system";
}

export function applyTheme(mode: ThemeMode): "light" | "dark" {
  const resolved = mode === "system" ? systemTheme() : mode;
  document.documentElement.dataset.wxTheme = resolved;
  document.body.dataset.wxTheme = resolved;
  return resolved;
}

interface ThemeCtx {
  mode: ThemeMode;
  resolved: "light" | "dark";
  setMode: (m: ThemeMode) => void;
}

const Ctx = createContext<ThemeCtx>({ mode: "system", resolved: "light", setMode: () => {} });

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [mode, setModeState] = useState<ThemeMode>(() => readThemeMode());
  const [resolved, setResolved] = useState<"light" | "dark">(() => (mode === "system" ? systemTheme() : mode));
  const modeRef = useRef(mode);
  modeRef.current = mode;

  useEffect(() => {
    setResolved(applyTheme(mode));
  }, [mode]);

  // macOS 宿主：把三态外观同步给原生窗口（system → Rust set_theme(None) 跟随系统
  // appearance；light/dark → 显式 NSAppearance）。Windows/Web 不调用，行为不变。
  // localStorage.wx.theme 三态仍由 setMode 持久化，这里只负责宿主同步。
  useEffect(() => {
    if (!isMac || !isHost) return;
    void callPlatformAction("platform.mac.set_appearance", { mode });
  }, [mode]);

  useEffect(() => {
    if (mode !== "system" || !window.matchMedia) return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => setResolved(applyTheme("system"));
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [mode]);

  // Wave 1 D 路：真实态把主题初值与外部变更接到 preferences（演示态不调任何 action）。
  // 读失败不炸首屏：设置页会独立 getPreferences 并展示错误态；这里保留本地主题兜底。
  useEffect(() => {
    if (isDemoMode()) return;
    const svc = themeService();
    let cancelled = false;
    const applyRemoteTheme = (raw: unknown) => {
      if (forced()) return; // URL ?theme= 强制优先于服务端偏好
      if (raw === "light" || raw === "dark" || raw === "system") {
        if (modeRef.current !== raw) setModeState(raw);
      }
    };
    void svc.settings
      .getPreferences()
      .then((p) => {
        if (!cancelled) applyRemoteTheme(p.theme);
      })
      .catch(() => {
        /* 首屏主题保留 localStorage/系统默认；错误由设置页呈现 */
      });
    const unsub = svc.settings.subscribe(() => {
      const p = svc.settings.snapshot().preferences;
      if (p) applyRemoteTheme(p.theme);
    });
    return () => {
      cancelled = true;
      unsub();
    };
  }, []);

  const setMode = useCallback((m: ThemeMode) => {
    const prev = modeRef.current;
    window.localStorage.setItem(KEY, m);
    setModeState(m);
    // 演示态：仅本地预览，绝不写 preferences（不许假成功）。
    if (isDemoMode()) return;
    void themeService()
      .settings.setPreferences({ theme: m })
      .catch((err: unknown) => {
        // 写失败：回滚主题开关与本地持久化，恢复 DOM 主题，并广播错误给设置页提示。
        window.localStorage.setItem(KEY, prev);
        setModeState(prev);
        applyTheme(prev);
        const message = err instanceof Error ? err.message : String(err);
        window.dispatchEvent(new CustomEvent(THEME_PERSIST_ERROR_EVENT, { detail: { message } }));
      });
  }, []);

  const value = useMemo(() => ({ mode, resolved, setMode }), [mode, resolved, setMode]);
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export const useTheme = () => useContext(Ctx);

/* ---------------- responsive breakpoints ---------------- */
export type Breakpoint = "wide" | "medium" | "compact" | "mini";
export function bpOf(width: number): Breakpoint {
  if (width >= 1080) return "wide";
  if (width >= 760) return "medium";
  if (width >= 560) return "compact";
  return "mini";
}
export function useBreakpoint(): { bp: Breakpoint; width: number } {
  const [w, setW] = useState(() => (typeof window === "undefined" ? 1440 : window.innerWidth));
  useEffect(() => {
    const onResize = () => setW(window.innerWidth);
    window.addEventListener("resize", onResize);
    const ro = new ResizeObserver(onResize);
    ro.observe(document.documentElement);
    return () => {
      window.removeEventListener("resize", onResize);
      ro.disconnect();
    };
  }, []);
  return { bp: bpOf(w), width: w };
}
