/**
 * macOS 平台集成总装（M2）。
 * 由 pages/overlays.tsx 以副作用方式 import；模块加载时在独立 React root 挂载，
 * 不依赖 main.tsx（禁改），因此 shell 路由与 login 路由都能拿到全局能力。
 *
 * 职责：
 *  - 挂载 macOS 右键菜单层；
 *  - 安装两指滑动返回、sheet 键盘兜底；
 *  - Dock badge（mac_set_badge，命令缺失静默跳过）；
 *  - 拖拽附件（tauri://drag-drop）→ dnd store；
 *  - 通知点击 → 聚焦主窗并跳到对应会话；
 *  - 原生菜单 mac:menu → 路由动作；
 *  - 拖拽文件时给输入区加高亮 class（仅视觉反馈，不改布局）。
 */
import { useEffect } from "react";
import { createRoot } from "react-dom/client";
import { isMac } from "../platform";
import { go, useRoute } from "../router";
import { CHATS } from "../data";
import { MacMenuLayer, installContextMenuDelegation } from "./context-menu";
import { installSwipeBack } from "./swipe";
import { installSheetKeys } from "./sheet-keys";
import { addAttachments } from "./dnd";
import {
  hostFocusWindow,
  hostSetBadge,
  onDragDrop,
  onMacMenu,
  onNotificationClick,
} from "./host";
import "./macos.css";

function MacIntegration() {
  const route = useRoute();

  useEffect(() => {
    installContextMenuDelegation();
    installSwipeBack();
    installSheetKeys();
  }, []);

  // Dock badge：未读数变化时上报；M1 命令不存在时 invokeHost 返回 null，静默跳过。
  useEffect(() => {
    const unread = CHATS.reduce((sum, c) => sum + (c.unread ?? 0), 0);
    void hostSetBadge(unread);
  }, [route.path]);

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

  // 通知中心点击：聚焦窗口并跳到演示会话。
  useEffect(
    () =>
      onNotificationClick(() => {
        void hostFocusWindow();
        go("/chats/c1");
      }),
    [],
  );

  // 原生菜单（契约 §2.4）。
  useEffect(
    () =>
      onMacMenu((id) => {
        if (id === "preferences") go("/settings");
        else if (id === "new_chat") go("/chats");
        else if (id === "find") go("/chats");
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
