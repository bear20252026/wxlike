import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import { invokeHost, isHost, isMac } from "./platform";

export type ThemeMode = "system" | "light" | "dark";
const KEY = "wx.theme";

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

  useEffect(() => {
    setResolved(applyTheme(mode));
  }, [mode]);

  // macOS 宿主：把三态外观同步给原生窗口（system → Rust set_theme(None) 跟随系统
  // appearance；light/dark → 显式 NSAppearance）。Windows/Web 不调用，行为不变。
  // localStorage.wx.theme 三态仍由 setMode 持久化，这里只负责宿主同步。
  useEffect(() => {
    if (!isMac || !isHost) return;
    void invokeHost("mac_set_appearance", { mode });
  }, [mode]);

  useEffect(() => {
    if (mode !== "system" || !window.matchMedia) return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => setResolved(applyTheme("system"));
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [mode]);

  const setMode = useCallback((m: ThemeMode) => {
    window.localStorage.setItem(KEY, m);
    setModeState(m);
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
