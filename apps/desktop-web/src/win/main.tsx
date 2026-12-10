import { StrictMode, useEffect } from "react";
import { createRoot } from "react-dom/client";
import "./win.css";
import { ThemeProvider, useBreakpoint } from "./theme";
import { ToastProvider } from "./ui";
import { go, segments, useRoute } from "./router";
import { invokeHost, isMac, onHostEvent, PLATFORM } from "./platform";
import { useAuthWindowSync } from "./use-auth-window-sync";
import { AppShell, ChatRows, ChatsListHead, ListColumn } from "./shell";
import { ChatContent } from "./pages/chat";
import { ContactsContent, ContactsList } from "./pages/contacts";
import { FavoritesContent, FavoritesList } from "./pages/favorites";
import { MomentsContent } from "./pages/moments";
import { DiscoverContent, DiscoverList } from "./pages/discover";
import { MiniAppsContent } from "./pages/miniapps";
import { ArticlesContent } from "./pages/articles";
import { SettingsContent } from "./pages/settings";
import { LoginContent } from "./pages/login";
import { FloatingWindow, ImagePreview, NotificationLayer } from "./pages/overlays";
import { DesktopAppServiceProvider, useAuth, useDesktopAppService } from "./service";
import { isDemoMode } from "./demo";
import { LockScreen } from "./pages/login/lock-screen";

/**
 * 事件流接线：`core_subscribe` + `ResumeCoordinator`（游标补发/去重/gap 重拉）
 * 由 service 统一持有，页面只消费域快照。演示态下**不订阅**，保证截图台
 * 不发任何真实请求。
 */
function useEventStream() {
  const service = useDesktopAppService();
  useEffect(() => {
    if (isDemoMode()) return;
    service.startEvents();
    return () => service.stopEvents();
  }, [service]);
}

/**
 * 会话引导 + 全局鉴权闸门（宿主层，页面不各自判断）：
 * 1. 冷启动 `loading` → `auth.restore()`（有本地凭据则直接进主界面）；
 * 2. `signed_out` / `error` → 回 `#/login`（`float` 悬浮窗与 `login` 自身除外）；
 * 3. `authenticated` 却停在 `#/login` → 进 `#/chats`；
 * 4. 全局锁屏：`auth.locked` 时覆盖 `LockScreen`，不渲染上个账号的数据。
 */
function useAuthGate() {
  const service = useDesktopAppService();
  const auth = useAuth();
  const route = useRoute();
  const demo = isDemoMode();

  useEffect(() => {
    if (demo) return;
    if (auth.phase === "loading") void service.auth.restore();
  }, [demo, auth.phase, service]);

  useEffect(() => {
    if (demo) return;
    const seg = segments(route.path)[0] ?? "chats";
    const onLogin = seg === "login";
    if ((auth.phase === "signed_out" || auth.phase === "error") && !onLogin && seg !== "float") {
      go("/login");
      return;
    }
    if (auth.phase === "authenticated" && onLogin) go("/chats");
  }, [demo, auth.phase, route.path]);

  return auth;
}

/** Cmd+Ctrl+Q（macOS）/ Win+L：锁屏走 service，不各页面自造。 */
function useLockShortcut() {
  const service = useDesktopAppService();
  useEffect(() => {
    if (isDemoMode()) return;
    const onKey = (e: KeyboardEvent) => {
      const mac = e.key.toLowerCase() === "q" && e.metaKey && e.ctrlKey;
      const win = e.key.toLowerCase() === "l" && (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey;
      if (mac || win) {
        e.preventDefault();
        void service.auth.lock().catch(() => {
          /* 锁屏失败由 auth 域 error 呈现，不打断按键 */
        });
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [service]);
}

function useGlobalKeys() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "F11") {
        e.preventDefault();
        void import("./bridge").then((m) => m.winControl("fullscreen"));
      }
      if (e.key === "," && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        go("/settings");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/**
 * macOS 原生菜单事件消费（Rust src/mac.rs 点击后 emit("mac:menu", {id})）。
 * 仅 isMac 时订阅；Windows/Web 无此事件，onHostEvent 优雅返回空解绑。
 */
function useMacMenu() {
  useEffect(() => {
    if (!isMac) return;
    let unsub: (() => void) | undefined;
    void onHostEvent("mac:menu", (payload) => {
      const id = (payload as { id?: string } | null)?.id;
      if (!id) return;
      switch (id) {
        case "preferences":
          // Cmd+, 打开设置
          go("/settings");
          break;
        case "new_chat":
          // Cmd+N 新建会话：先到达聊天列表，再广播给页面层（M2）执行新建。
          go("/chats");
          window.dispatchEvent(new CustomEvent("wx:new-chat"));
          break;
        case "find":
          // Cmd+F 聚焦搜索框
          go("/chats");
          window.dispatchEvent(new CustomEvent("wx:focus-search"));
          window.setTimeout(() => {
            document.querySelector<HTMLInputElement>(".wx-search input")?.focus();
          }, 120);
          break;
        case "close_window":
          // Cmd+W 关窗不退出：Rust 菜单侧已 hide；这里再走 win_control close，
          // 经 CloseRequested 拦截为隐藏，双保险且不结束进程。
          void invokeHost("win_control", { action: "close" });
          break;
        default:
          break;
      }
    }).then((u) => {
      unsub = u;
    });
    return () => {
      unsub?.();
    };
  }, []);
}

function Shell() {
  const route = useRoute();
  const { bp } = useBreakpoint();
  useGlobalKeys();
  useMacMenu();
  useEventStream();
  useAuthGate();
  useLockShortcut();
  useAuthWindowSync();
  const auth = useAuth();
  const seg = segments(route.path);
  const top = seg[0] ?? "chats";
  const id = seg[1];
  const sub = seg[1];
  const panel = route.params.get("panel") ?? undefined;

  const compact = bp === "compact" || bp === "mini";
  const inChat = top === "chats" && Boolean(id);

  // 锁屏优先于任何路由：只渲染遮罩 + 账号名，绝不把上个账号的会话/消息留在屏上。
  if (!isDemoMode() && (auth.locked || auth.phase === "locked")) {
    return <LockScreen account={auth.account} />;
  }

  if (top === "login") {
    return <LoginContent state={route.params.get("state") ?? "waiting"} />;
  }
  if (top === "float") {
    return <FloatingWindow />;
  }

  const list =
    top === "contacts" ? (
      <ContactsList />
    ) : top === "favorites" ? (
      <FavoritesList />
    ) : top === "discover" ? (
      <DiscoverList />
    ) : (
      <ListColumn head={<ChatsListHead />}>
        <ChatRows activeId={id} />
      </ListColumn>
    );

  const content =
    top === "chats" ? (
      <ChatContent chatId={id} panel={panel} />
    ) : top === "contacts" ? (
      <ContactsContent id={id} />
    ) : top === "favorites" ? (
      <FavoritesContent id={id} />
    ) : top === "discover" ? (
      sub === "moments" ? <MomentsContent /> : sub === "mini" ? <MiniAppsContent /> : sub === "articles" ? <ArticlesContent /> : <DiscoverContent sub={sub} />
    ) : top === "settings" ? (
      <SettingsContent tab={route.params.get("tab") ?? "general"} />
    ) : (
      <ChatContent />
    );

  return (
    <AppShell
      active={top}
      pane={compact && (inChat || top !== "chats") ? "content" : "list"}
      list={list}
    >
      {content}
      <NotificationLayer open={route.params.get("notify") === "1"} />
      <ImagePreview open={route.params.get("preview") === "1"} />
    </AppShell>
  );
}

// 平台标记写到 <html data-wx-platform>，供 win.css 的 /* macOS */ 段命中。
// PLATFORM 来自 platform.ts：宿主 init script 注入（window.__WXLIKE_PLATFORM）
// 优先，UA 兜底；纯浏览器为 "web"。
document.documentElement.dataset.wxPlatform = PLATFORM;

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ThemeProvider>
      <ToastProvider>
        {/* Wave 0：唯一领域服务层 Provider；本轮页面尚未全部迁移，先完成接线与单例冻结。 */}
        <DesktopAppServiceProvider>
          <Shell />
        </DesktopAppServiceProvider>
      </ToastProvider>
    </ThemeProvider>
  </StrictMode>,
);
