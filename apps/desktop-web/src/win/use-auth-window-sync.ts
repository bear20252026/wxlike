/**
 * 登录态窗口尺寸同步（r43/win）。
 *
 * 冷启动主窗 `visible:false`，auth restore 判定后先 resize/restore 再 show；
 * 登录成功扩主窗、锁屏/登出缩回紧凑；loading 阶段不动窗口。
 * 纯编排见 ./window-size，本文件只做 Tauri bridge 适配与 React 订阅。
 */
import { useEffect, useRef } from "react";
import { useAuth } from "./service";
import { segments, useRoute } from "./router";
import { isDemoMode } from "./demo";
import { winResize, winRestoreStartup, winShow } from "./bridge";
import {
  syncWindowToAuth,
  tierForAuthPhase,
  type WindowHost,
  type WindowTier,
} from "./window-size";

const windowHost: WindowHost = {
  resize: async (width, height) => (await winResize(width, height)) ?? { ok: false },
  show: async () => {
    await winShow();
  },
  restoreStartup: async () => (await winRestoreStartup()) ?? { ok: false },
};

export function useAuthWindowSync() {
  const auth = useAuth();
  const route = useRoute();
  const demo = isDemoMode();
  const startupRef = useRef(true);
  const lastTierRef = useRef<WindowTier | null>(null);
  const demoDoneRef = useRef(false);

  // 演示态无 auth restore：按路由档位直接显示（窗口默认 visible:false）。
  useEffect(() => {
    if (!demo || demoDoneRef.current) return;
    demoDoneRef.current = true;
    const seg = segments(route.path)[0] ?? "chats";
    const tier: WindowTier = seg === "login" || seg === "float" ? "compact" : "main";
    void syncWindowToAuth("authenticated", false, windowHost, {
      startup: true,
      lastTier: null,
      forceTier: tier,
    }).then((r) => {
      startupRef.current = false;
      lastTierRef.current = r.tier;
    });
  }, [demo, route.path]);

  useEffect(() => {
    if (demo) return;
    const seg = segments(route.path)[0] ?? "chats";
    // 悬浮窗路由不经过 auth 闸门：冷启动也要按紧凑档显示，避免窗口一直隐藏。
    if (seg === "float" && startupRef.current) {
      startupRef.current = false;
      void syncWindowToAuth("signed_out", false, windowHost, { startup: true, lastTier: null });
      return;
    }
    const tier = tierForAuthPhase(auth.phase, auth.locked);
    if (!tier) return; // loading：等 restore 判定，窗口保持隐藏
    const isStartup = startupRef.current;
    void syncWindowToAuth(auth.phase, auth.locked, windowHost, {
      startup: isStartup,
      lastTier: lastTierRef.current,
    }).then((r) => {
      if (r.tier) {
        startupRef.current = false;
        lastTierRef.current = r.tier;
      }
    });
  }, [auth.phase, auth.locked, route.path, demo]);
}
