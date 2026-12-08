import { StrictMode, useEffect } from "react";
import { createRoot } from "react-dom/client";
import "./win.css";
import { ThemeProvider, useBreakpoint } from "./theme";
import { ToastProvider } from "./ui";
import { go, segments, useRoute } from "./router";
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

function Shell() {
  const route = useRoute();
  const { bp } = useBreakpoint();
  useGlobalKeys();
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

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ThemeProvider>
      <ToastProvider>
        <Shell />
      </ToastProvider>
    </ThemeProvider>
  </StrictMode>,
);
