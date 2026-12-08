import { StrictMode, useEffect } from "react";
import { createRoot } from "react-dom/client";
import "./win.css";
import { ThemeProvider, useBreakpoint } from "./theme";
import { ToastProvider } from "./ui";
import { go, segments, useRoute } from "./router";
import { invokeHost, isMac, onHostEvent, PLATFORM } from "./platform";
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
import { DesktopAppServiceProvider } from "./service";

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
  const seg = segments(route.path);
  const top = seg[0] ?? "chats";
  const id = seg[1];
  const sub = seg[1];
  const panel = route.params.get("panel") ?? undefined;

  const compact = bp === "compact" || bp === "mini";
  const inChat = top === "chats" && Boolean(id);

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
