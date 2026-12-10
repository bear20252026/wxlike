/**
 * macOS 右键菜单（M2）。
 * 通过 document 捕获阶段的 contextmenu 事件做事件委托，无需改动 shell.tsx /
 * contacts-view.tsx / favorites-view.tsx 等禁改文件：
 *   会话行(.wx-list__body .wx-row)、联系人行(.contacts-person)、
 *   收藏卡(.fav-card)、消息气泡(.wx-msg__bubble)。
 * Windows/Web 下 installContextMenuDelegation 直接返回，保持浏览器默认行为。
 * 菜单：圆角 6px、阴影、分隔线、禁用项灰、hover #0a84ff、外部点击/Esc 关闭、键盘可达。
 */
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../icons";
import { go } from "../router";
import { isHost, isMac } from "../platform";
import { CHATS } from "../data";
import { CONTACT_GROUPS_LOCAL } from "../pages/contacts/contacts-data";
import { hostSaveFile } from "./host";
import { showMacToast } from "./toast";

export interface MacMenuItem {
  label?: string;
  icon?: string;
  shortcut?: string;
  disabled?: boolean;
  danger?: boolean;
  separator?: boolean;
  /** 禁用项的悬停原因（如转发在演示消息上不可用）。 */
  title?: string;
  onClick?: () => void;
}

interface MenuState {
  x: number;
  y: number;
  items: MacMenuItem[];
}

let setStateFn: ((s: MenuState | null) => void) | null = null;

export function showMacContextMenu(x: number, y: number, items: MacMenuItem[]): void {
  setStateFn?.({ x, y, items });
}

export function closeMacContextMenu(): void {
  setStateFn?.(null);
}

const PEOPLE = CONTACT_GROUPS_LOCAL.flatMap((g) => g.people);

async function copyText(text: string): Promise<void> {
  if (!text) return;
  try {
    await navigator.clipboard.writeText(text);
    showMacToast("已复制");
  } catch {
    showMacToast("复制失败");
  }
}

async function saveViaHost(defaultName: string): Promise<void> {
  if (!isHost) {
    showMacToast("仅在桌面端可用");
    return;
  }
  const path = await hostSaveFile(defaultName);
  if (path) showMacToast("已保存（演示）");
}

/* ---------------- 各类目标的菜单项 ---------------- */

function openChatRowMenu(row: HTMLElement, e: MouseEvent): void {
  const rows = Array.from(document.querySelectorAll<HTMLElement>(".wx-list__body .wx-row"));
  const chat = CHATS[rows.indexOf(row)];
  const name = chat?.name ?? "会话";
  showMacContextMenu(e.clientX, e.clientY, [
    { label: "打开会话", icon: "chat", onClick: () => chat && go(`/chats/${chat.id}`) },
    { label: "复制会话名称", icon: "link", onClick: () => void copyText(name) },
    { separator: true },
    { label: "标记为已读", icon: "check", onClick: () => showMacToast("演示态：未读状态未接入") },
    { label: "置顶会话", icon: "pin", onClick: () => showMacToast("演示态：置顶未接入") },
    { separator: true },
    { label: "删除会话", icon: "trash", danger: true, onClick: () => showMacToast("演示态：删除未接入") },
  ]);
}

function openContactMenu(row: HTMLElement, e: MouseEvent): void {
  const rows = Array.from(document.querySelectorAll<HTMLElement>(".contacts-person"));
  const person = PEOPLE[rows.indexOf(row)];
  const name = person?.name ?? "联系人";
  showMacContextMenu(e.clientX, e.clientY, [
    { label: "发消息", icon: "chat", onClick: () => person && go(`/contacts/${person.id}`) },
    { label: "查看资料", icon: "contacts", onClick: () => person && go(`/contacts/${person.id}`) },
    { label: "复制备注", icon: "link", onClick: () => void copyText(person?.sub || name) },
    { separator: true },
    { label: "星标朋友", icon: "bookmark", onClick: () => showMacToast("演示态：星标未接入") },
  ]);
}

function openFavMenu(card: HTMLElement, e: MouseEvent): void {
  const title = card.querySelector(".fav-card__title")?.textContent?.trim() || "收藏";
  showMacContextMenu(e.clientX, e.clientY, [
    { label: "打开收藏", icon: "box", onClick: () => showMacToast("打开收藏（演示态）") },
    { label: "复制标题", icon: "link", onClick: () => void copyText(title) },
    { label: "保存到本地", icon: "download", onClick: () => void saveViaHost(`${title}.txt`) },
    { separator: true },
    { label: "取消收藏", icon: "trash", danger: true, onClick: () => showMacToast("演示态：取消收藏未接入") },
  ]);
}

function openMessageMenu(bubble: HTMLElement, e: MouseEvent): void {
  const text = bubble.textContent?.trim() || "";
  // 真实态消息气泡由 chat/messages.tsx 写入 data-msg-id/data-conv-id；
  // 演示态 fixture 气泡没有这两个属性，转发项禁用并通过 title 给出原因。
  const msgId = bubble.getAttribute("data-msg-id") ?? "";
  const convId = bubble.getAttribute("data-conv-id") ?? "";
  showMacContextMenu(e.clientX, e.clientY, [
    { label: "复制文本", icon: "link", disabled: !text, onClick: () => void copyText(text) },
    { label: "引用", icon: "chat", disabled: !text, onClick: () => showMacToast("演示态：引用未接入") },
    {
      label: "转发",
      icon: "send",
      disabled: !msgId,
      title: msgId ? "转发到其他会话" : "当前消息不支持转发（演示消息）",
      onClick: () => {
        if (!msgId) return;
        // 交给聊天页 RealMessageList 挂载的 ForwardPickerModal 打开会话选择器。
        window.dispatchEvent(new CustomEvent("wx:forward-message", { detail: { convId, msgId } }));
      },
    },
    { separator: true },
    { label: "另存为…", icon: "download", onClick: () => void saveViaHost("message.txt") },
    { label: "撤回", icon: "trash", danger: true, onClick: () => showMacToast("演示态：撤回未接入") },
  ]);
}

/* ---------------- 全局事件委托 ---------------- */

let installed = false;

export function installContextMenuDelegation(): void {
  if (!isMac || installed || typeof document === "undefined") return;
  installed = true;
  document.addEventListener(
    "contextmenu",
    (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (!target || target.closest(".wx-mac-menu")) return;
      const bubble = target.closest(".wx-msg__bubble");
      if (bubble) {
        e.preventDefault();
        openMessageMenu(bubble as HTMLElement, e);
        return;
      }
      const fav = target.closest(".fav-card");
      if (fav) {
        e.preventDefault();
        openFavMenu(fav as HTMLElement, e);
        return;
      }
      const contact = target.closest(".contacts-person");
      if (contact) {
        e.preventDefault();
        openContactMenu(contact as HTMLElement, e);
        return;
      }
      const chatRow = target.closest(".wx-list__body .wx-row");
      if (chatRow) {
        e.preventDefault();
        openChatRowMenu(chatRow as HTMLElement, e);
      }
    },
    true,
  );
}

/* ---------------- 菜单渲染层（由 MacIntegration 挂载） ---------------- */

export function MacMenuLayer() {
  const [state, setState] = useState<MenuState | null>(null);
  const [pos, setPos] = useState({ x: 0, y: 0 });
  const ref = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    setStateFn = setState;
    return () => {
      setStateFn = null;
    };
  }, []);

  useLayoutEffect(() => {
    if (!state || !ref.current) return;
    const r = ref.current.getBoundingClientRect();
    const x = Math.max(8, Math.min(state.x, window.innerWidth - r.width - 8));
    const y = Math.max(8, Math.min(state.y, window.innerHeight - r.height - 8));
    setPos({ x, y });
  }, [state]);

  useEffect(() => {
    if (!state) return;
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) closeMacContextMenu();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        closeMacContextMenu();
      }
    };
    const close = () => closeMacContextMenu();
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("resize", close);
    window.addEventListener("scroll", close, true);
    window.addEventListener("blur", close);
    return () => {
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("blur", close);
    };
  }, [state]);

  useEffect(() => {
    if (!state) return;
    const t = window.setTimeout(() => {
      ref.current?.querySelector<HTMLButtonElement>(".wx-mac-menu__item:not(:disabled)")?.focus();
    }, 0);
    return () => window.clearTimeout(t);
  }, [state]);

  if (!state) return null;

  const onMenuKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    const items = Array.from(
      ref.current?.querySelectorAll<HTMLButtonElement>(".wx-mac-menu__item:not(:disabled)") ?? [],
    );
    if (!items.length) return;
    const idx = items.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "ArrowDown") {
      e.preventDefault();
      items[(idx + 1) % items.length].focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      items[(idx - 1 + items.length) % items.length].focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      items[0].focus();
    } else if (e.key === "End") {
      e.preventDefault();
      items[items.length - 1].focus();
    } else if (e.key === "Tab") {
      closeMacContextMenu();
    }
  };

  return createPortal(
    <div
      ref={ref}
      className="wx-mac-menu"
      role="menu"
      aria-label="上下文菜单"
      style={{ left: pos.x, top: pos.y }}
      onKeyDown={onMenuKeyDown}
    >
      {state.items.map((it, i) =>
        it.separator ? (
          <div key={`sep-${i}`} className="wx-mac-menu__sep" role="separator" />
        ) : (
          <button
            key={`item-${i}`}
            type="button"
            role="menuitem"
            className={
              "wx-mac-menu__item" +
              (it.danger ? " wx-mac-menu__item--danger" : "") +
              (it.disabled ? " is-disabled" : "")
            }
            disabled={it.disabled}
            title={it.title ?? it.label}
            onClick={() => {
              it.onClick?.();
              closeMacContextMenu();
            }}
          >
            {it.icon && <Icon name={it.icon} size={14} />}
            <span className="wx-mac-menu__label">{it.label}</span>
            {it.shortcut && <span className="wx-mac-menu__shortcut">{it.shortcut}</span>}
          </button>
        ),
      )}
    </div>,
    document.body,
  );
}
