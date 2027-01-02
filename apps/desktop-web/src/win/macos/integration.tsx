/**
 * macOS 平台集成总装（M2）。
 * 由 pages/overlays.tsx 以副作用方式 import；模块加载时在独立 React root 挂载，
 * 不依赖 main.tsx（禁改），因此 shell 路由与 login 路由都能拿到全局能力。
 *
 * 职责：
 *  - 挂载 macOS 右键菜单层；
 *  - 安装两指滑动返回、sheet 键盘兜底；
 *  - Dock badge（platform.mac.set_badge，宿主不可用时静默跳过）；
 *  - 拖拽附件（tauri://drag-drop）→ dnd store；
 *  - 通知点击 → 聚焦主窗并跳到对应会话；
 *  - 原生菜单 mac:menu → 路由动作；
 *  - 拖拽文件时给输入区加高亮 class（仅视觉反馈，不改布局）。
 */
import { useEffect, useSyncExternalStore } from "react";
import { createRoot } from "react-dom/client";
import { isMac } from "../platform";
import { go, useRoute } from "../router";
import { CHATS } from "../data";
import { isDemoMode } from "../demo";
import { getDesktopAppService } from "../service";
import { MacMenuLayer, installContextMenuDelegation } from "./context-menu";
import { installSwipeBack } from "./swipe";
import { installSheetKeys } from "./sheet-keys";
import { addAttachments } from "./dnd";
import {
  hostCloseWindow,
  hostFocusWindow,
  hostSetBadge,
  onDragDrop,
  onMacMenu,
  onNotificationClick,
} from "./host";
import "./macos.css";

/**
 * 通知点击 payload → 真实会话 id。
 * 宿主 notification 插件各版本字段位置不一（顶层 / payload / data / notification），
 * 这里只接受非空字符串；取不到一律返回 null，由调用方回会话列表，绝不臆造 "c1"。
 */
export function extractNotificationConvId(payload: unknown): string | null {
  if (!payload || typeof payload !== "object") return null;
  const p = payload as Record<string, unknown>;
  const nested = (p.payload ?? p.data ?? p.notification) as Record<string, unknown> | undefined;
  const candidates: unknown[] = [
    p.conv_id,
    p.conversation_id,
    p.convId,
    p.conversationId,
    nested?.conv_id,
    nested?.conversation_id,
    nested?.convId,
    nested?.conversationId,
  ];
  for (const candidate of candidates) {
    if (typeof candidate === "string" && candidate.trim()) return candidate.trim();
  }
  return null;
}

/**
 * new_chat 的真实新建入口：跳通讯录选人。
 * 通讯录真实态（pages/contacts/contacts-real.tsx）选中联系人后走
 * `svc.conversation.ensure(peerUserId)` 建/取会话再跳 `/chats/:convId`；
 * 桥里没有“空白会话”概念，因此不能直接建会话，也不允许静默跳 `/chats` 列表。
 * 原生菜单由 ui/src-tauri/src/mac.rs 构建，前端没有动态禁用菜单项的桥
 * （platform.mac.* 仅有 prefs / set_appearance / set_badge / focus_window），
 * 故在前端把动作落到真实可用的联系人选择页；若后续提供菜单禁用桥，应在宿主侧禁用该项。
 */
export const NEW_CHAT_ROUTE = "/contacts";

/** 原生菜单 id → 前端路由动作（纯函数，便于单测）；未知 id 返回 null。 */
export function macMenuRoute(id: string): string | null {
  if (id === "preferences") return "/settings";
  if (id === "new_chat") return NEW_CHAT_ROUTE;
  if (id === "find") return "/chats";
  return null;
}

/**
 * find（Cmd+F）：先确保在聊天列表，再广播 wx:focus-search 让聊天页聚焦搜索框，
 * 并在挂载后直接 focus 一次输入框（与历史 main.tsx 行为一致，收敛到 macOS 集成唯一路径）。
 */
export function focusChatSearchInput(): void {
  window.dispatchEvent(new CustomEvent("wx:focus-search"));
  window.setTimeout(() => {
    document.querySelector<HTMLInputElement>(".wx-search input")?.focus();
  }, 120);
}

/**
 * 原生菜单 id 的非路由副作用（纯函数，便于单测）：
 * find → 聚焦搜索；close_window → 宿主关窗；其余无副作用。
 * 路由跳转统一由 macMenuRoute 负责，避免 main.tsx 与本模块重复订阅 mac:menu。
 */
export function macMenuExtraAction(id: string): "focus-search" | "close-window" | null {
  if (id === "find") return "focus-search";
  if (id === "close_window") return "close-window";
  return null;
}

/** 演示态 Dock 角标：保留 CHATS fixture 求和（仅 ?demo=1 截图基线使用）。 */
export function demoFixtureUnread(): number {
  return CHATS.reduce((sum, c) => sum + (c.unread ?? 0), 0);
}

/** 真实态取服务层 conversation.unreadTotal；演示态取 fixture 求和，两种模式互不污染。 */
export function selectDockUnread(demo: boolean, realUnreadTotal: number): number {
  return demo ? demoFixtureUnread() : realUnreadTotal;
}

/**
 * 订阅真实会话域未读汇总。MacIntegration 挂在独立 React root（模块加载时
 * createRoot 挂载），拿不到 DesktopAppServiceProvider context，故直接用进程单例
 * （与 main.tsx Provider 默认注入的是同一个实例）。
 */
function useDockUnread(): number {
  const svc = getDesktopAppService();
  const state = useSyncExternalStore(svc.conversation.subscribe, svc.conversation.snapshot);
  useEffect(() => {
    if (!state.loaded && !state.loading) void svc.conversation.list();
  }, [svc, state.loaded, state.loading]);
  return state.unreadTotal;
}

export function MacIntegration() {
  const route = useRoute();
  const demo = isDemoMode();
  const realUnreadTotal = useDockUnread();
  const unread = selectDockUnread(demo, realUnreadTotal);

  useEffect(() => {
    installContextMenuDelegation();
    installSwipeBack();
    installSheetKeys();
  }, []);

  // Dock badge：未读数变化时上报；M1 命令不存在时 invokeHost 返回 null，静默跳过。
  // 真实态唯一来源是 conversation.unreadTotal（服务层按真实会话列表汇总）；
  // 演示态保留 fixture 求和，避免截图基线回归。
  useEffect(() => {
    void hostSetBadge(unread);
  }, [unread, route.path]);

  // 拖拽附件。
  useEffect(
    () =>
      onDragDrop((p) => {
        if (p?.type === "drop" && Array.isArray(p.paths) && p.paths.length) {
          addAttachments(p.paths);
        }
      }),
    [],
  );

  // 通知中心点击：聚焦主窗并按通知携带的真实会话 id 跳转；
  // 拿不到 id 时回会话列表，绝不硬编码 c1。
  useEffect(
    () =>
      onNotificationClick((payload) => {
        void hostFocusWindow();
        const convId = extractNotificationConvId(payload);
        go(convId ? `/chats/${convId}` : "/chats");
      }),
    [],
  );

  // 原生菜单（契约 §2.4）——macOS 菜单事件的唯一前端处理路径：
  // 路由动作走 macMenuRoute；find 额外聚焦搜索；close_window 走宿主关窗。
  // 历史上 main.tsx 也订阅 mac:menu 并对 new_chat 广播无人监听的 wx:new-chat，
  // 已收敛删除，避免 /chats 与 /contacts 两条路径互相覆盖。
  useEffect(
    () =>
      onMacMenu((id) => {
        const target = macMenuRoute(id);
        if (target) go(target);
        const extra = macMenuExtraAction(id);
        if (extra === "focus-search") focusChatSearchInput();
        else if (extra === "close-window") void hostCloseWindow();
      }),
    [],
  );

  // 探测 shell 标题栏（M1 合入的 .wx-titlebar），供 macos.css 让 sheet 避让标题栏；
  // 登录等独立路由不渲染 AppShell，故无该节点，sheet 保持贴顶。
  useEffect(() => {
    const update = () => {
      if (document.querySelector(".wx-titlebar")) {
        document.body.dataset.wxTitlebar = "1";
      } else {
        delete document.body.dataset.wxTitlebar;
      }
    };
    update();
    const mo = new MutationObserver(update);
    mo.observe(document.body, { childList: true, subtree: true });
    window.addEventListener("hashchange", update);
    return () => {
      mo.disconnect();
      window.removeEventListener("hashchange", update);
    };
  }, []);

  // 拖拽进入窗口时的输入区高亮（纯 class 切换，不改变尺寸）。
  useEffect(() => {
    let depth = 0;
    const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer?.types ?? []).includes("Files");
    const onEnter = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      depth += 1;
      document.body.dataset.wxMacDragging = "1";
    };
    const onLeave = () => {
      depth = Math.max(0, depth - 1);
      if (depth === 0) delete document.body.dataset.wxMacDragging;
    };
    const onDrop = () => {
      depth = 0;
      delete document.body.dataset.wxMacDragging;
    };
    document.addEventListener("dragenter", onEnter);
    document.addEventListener("dragleave", onLeave);
    document.addEventListener("drop", onDrop);
    return () => {
      document.removeEventListener("dragenter", onEnter);
      document.removeEventListener("dragleave", onLeave);
      document.removeEventListener("drop", onDrop);
    };
  }, []);

  return <MacMenuLayer />;
}

if (isMac && typeof document !== "undefined") {
  const mount = document.createElement("div");
  mount.id = "wx-mac-integration";
  document.body.appendChild(mount);
  createRoot(mount).render(<MacIntegration />);
}
