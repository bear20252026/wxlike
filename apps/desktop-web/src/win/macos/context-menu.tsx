/**
 * macOS 右键菜单（M2）。
 * 通过 document 捕获阶段的 contextmenu 事件做事件委托，无需改动 shell.tsx /
 * contacts-view.tsx / favorites-view.tsx 等禁改文件：
 *   会话行(.wx-list__body .wx-row)、联系人行(.contacts-person)、
 *   收藏卡(.fav-card)、消息气泡(.wx-msg__bubble)。
 * Windows/Web 下 installContextMenuDelegation 直接返回，保持浏览器默认行为。
 * 菜单：圆角 6px、阴影、分隔线、禁用项灰、hover #0a84ff、外部点击/Esc 关闭、键盘可达。
 *
 * 缺口9 接真口径（本轮）：
 *  - 不再用 DOM 行下标映射 CHATS / CONTACT_GROUPS_LOCAL fixture（真实态会错位）；
 *    一律读 data-conv-id / data-user-id / data-fav-id / data-msg-id。
 *  - 写操作走 getDesktopAppService() 单例（pin/mute/markRead/setStar/recall）与
 *    favorites-api（favorite.remove / favorite.add）；失败如实 toast，不伪造成功。
 *  - 桥缺失的动作（conversation.delete、引用/回复输入）渲染为禁用项并在 title 说明原因，
 *    绝不 toast“演示态：未接入”冒充已执行。
 *  - 转发保留 wx:forward-message 真实事件（由聊天页 ForwardPickerModal 承接）。
 */
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../icons";
import { go } from "../router";
import { isHost, isMac } from "../platform";
import { getDesktopAppService } from "../service/singleton";
import { addFavoriteNote } from "../pages/favorites/favorites-api";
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

/** 右键菜单实际用到的 service 子集（结构类型，便于单测注入替身）。 */
export interface ContextMenuService {
  conversation: {
    snapshot(): {
      items: Array<{ conv_id: string; title?: string; pinned?: boolean; muted?: boolean }>;
    };
    select(id: string): void;
    setPinned(id: string, value: boolean): Promise<void>;
    setMuted(id: string, value: boolean): Promise<void>;
  };
  message: {
    markRead(convId: string): Promise<void>;
    recall(convId: string, msgId: string): Promise<void>;
  };
  contact: {
    snapshot(): { items: Array<{ user_id: string; name?: string; star?: boolean }> };
    setStar(userId: string, star: boolean): Promise<unknown>;
  };
}

let setStateFn: ((s: MenuState | null) => void) | null = null;

export function showMacContextMenu(x: number, y: number, items: MacMenuItem[]): void {
  setStateFn?.({ x, y, items });
}

export function closeMacContextMenu(): void {
  setStateFn?.(null);
}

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
  if (path) showMacToast("已保存到本地");
}

function errorText(e: unknown): string {
  return e instanceof Error && e.message ? e.message : "操作失败";
}

/** 执行写操作：成功才提示成功，失败原样透出错误，不伪造成功态。 */
function runAction(promise: Promise<void>, okMessage: string): void {
  promise
    .then(() => showMacToast(okMessage))
    .catch((e: unknown) => showMacToast(errorText(e)));
}

function getService(): ContextMenuService | null {
  try {
    return getDesktopAppService() as unknown as ContextMenuService;
  } catch {
    return null;
  }
}

/**
 * 保证每个菜单项都带显式 `disabled: boolean`（分隔符除外）。
 * 启用项若省略该字段，读取 `.disabled` 会得到 undefined，既不利于单测断言，
 * 也容易让渲染层 `disabled={it.disabled}` 与样式判定产生歧义；这里统一归一化。
 */
function withExplicitDisabled<A extends unknown[]>(
  build: (...args: A) => MacMenuItem[],
): (...args: A) => MacMenuItem[] {
  return (...args: A) =>
    build(...args).map((it) =>
      it.separator ? it : { ...it, disabled: Boolean(it.disabled) },
    );
}

/* ---------------- 各类目标的菜单项（纯构建函数，便于单测） ---------------- */

function buildChatRowMenuRaw(row: HTMLElement, deps: ContextMenuService | null): MacMenuItem[] {
  const id = row.getAttribute("data-conv-id") ?? "";
  const name = row.querySelector(".wx-row__name")?.textContent?.trim() || "会话";

  // 无真实会话标识（演示 fixture 行 / 数据未就绪）：只保留剪贴板等无副作用项，
  // 写操作全部禁用并说明原因，不再用行下标映射 fixture。
  if (!id || !deps) {
    return [
      { label: "打开会话", icon: "chat", disabled: true, title: "缺少真实会话标识（演示态或数据未加载）" },
      { label: "复制会话名称", icon: "link", onClick: () => void copyText(name) },
      { separator: true },
      { label: "标记为已读", icon: "check", disabled: true, title: "缺少真实会话标识" },
      { label: "置顶会话", icon: "pin", disabled: true, title: "缺少真实会话标识" },
      { label: "消息免打扰", icon: "mute", disabled: true, title: "缺少真实会话标识" },
      { separator: true },
      { label: "删除会话", icon: "trash", danger: true, disabled: true, title: "当前桥未提供 conversation.delete，暂不支持删除" },
    ];
  }

  const conv = deps.conversation.snapshot().items.find((c) => c.conv_id === id);
  const pinned = Boolean(conv?.pinned);
  const muted = Boolean(conv?.muted);

  return [
    {
      label: "打开会话",
      icon: "chat",
      onClick: () => {
        deps.conversation.select(id);
        go(`/chats/${id}`);
      },
    },
    { label: "复制会话名称", icon: "link", onClick: () => void copyText(conv?.title || name) },
    { separator: true },
    {
      label: "标记为已读",
      icon: "check",
      onClick: () => runAction(deps.message.markRead(id), "已标记为已读"),
    },
    {
      label: pinned ? "取消置顶" : "置顶会话",
      icon: "pin",
      onClick: () => runAction(deps.conversation.setPinned(id, !pinned), pinned ? "已取消置顶" : "已置顶"),
    },
    {
      label: muted ? "取消免打扰" : "消息免打扰",
      icon: "mute",
      onClick: () => runAction(deps.conversation.setMuted(id, !muted), muted ? "已取消免打扰" : "已开启免打扰"),
    },
    { separator: true },
    // 桥缺失：conversation.delete 未在 core_bridge 注册，禁用并说明，不 toast 假成功。
    { label: "删除会话", icon: "trash", danger: true, disabled: true, title: "当前桥未提供 conversation.delete，暂不支持删除" },
  ];
}

function buildContactMenuRaw(row: HTMLElement, deps: ContextMenuService | null): MacMenuItem[] {
  const id = row.getAttribute("data-user-id") ?? "";
  const name = row.querySelector(".wx-row__name")?.textContent?.trim() || "联系人";

  if (!id || !deps) {
    return [
      { label: "发消息", icon: "chat", disabled: true, title: "缺少真实联系人标识（演示态或数据未加载）" },
      { label: "查看资料", icon: "contacts", disabled: true, title: "缺少真实联系人标识" },
      { label: "复制备注", icon: "link", onClick: () => void copyText(name) },
      { separator: true },
      { label: "星标朋友", icon: "bookmark", disabled: true, title: "缺少真实联系人标识" },
    ];
  }

  const person = deps.contact.snapshot().items.find((c) => c.user_id === id);
  const starred = Boolean(person?.star);

  return [
    { label: "发消息", icon: "chat", onClick: () => go(`/contacts/${id}`) },
    { label: "查看资料", icon: "contacts", onClick: () => go(`/contacts/${id}`) },
    { label: "复制备注", icon: "link", onClick: () => void copyText(person?.name || name) },
    { separator: true },
    {
      label: starred ? "取消星标" : "星标朋友",
      icon: "bookmark",
      onClick: () =>
        deps.contact
          .setStar(id, !starred)
          .then(() => showMacToast(starred ? "已取消星标" : "已星标朋友"))
          .catch((e: unknown) => showMacToast(errorText(e))),
    },
  ];
}

function buildFavMenuRaw(card: HTMLElement): MacMenuItem[] {
  const id = card.getAttribute("data-fav-id") ?? "";
  const title = card.querySelector(".fav-card__title")?.textContent?.trim() || "收藏";

  return [
    // 收藏卡本身就在收藏页，直接触发卡片 onClick（打开详情），避免跨组件事件。
    {
      label: "打开收藏",
      icon: "box",
      disabled: !id,
      title: id ? "打开该收藏详情" : "缺少收藏标识",
      onClick: () => card.click(),
    },
    { label: "复制标题", icon: "link", onClick: () => void copyText(title) },
    { label: "保存到本地", icon: "download", onClick: () => void saveViaHost(`${title}.txt`) },
    { separator: true },
    {
      label: "取消收藏",
      icon: "trash",
      danger: true,
      disabled: !id,
      title: id ? "调用 favorite.remove" : "缺少收藏标识",
      onClick: () => {
        if (!id) return;
        // 交给 favorites-real 页面的乐观删除管线（含失败回滚），避免绕过页面本地态。
        window.dispatchEvent(new CustomEvent("wx:remove-favorite", { detail: { id } }));
      },
    },
  ];
}

function buildMessageMenuRaw(bubble: HTMLElement, deps: ContextMenuService | null): MacMenuItem[] {
  const text = bubble.textContent?.trim() || "";
  // 真实态消息气泡由 chat/messages.tsx 写入 data-msg-id/data-conv-id/data-direction/data-state；
  // 演示态 fixture 气泡没有这些属性，转发/撤回/收藏项禁用并通过 title 给出原因。
  const msgId = bubble.getAttribute("data-msg-id") ?? "";
  const convId = bubble.getAttribute("data-conv-id") ?? "";
  const direction = bubble.getAttribute("data-direction") ?? "";
  const state = bubble.getAttribute("data-state") ?? "";
  const canRecall = Boolean(msgId && convId && direction === "out" && state !== "RECALLED");

  return [
    { label: "复制文本", icon: "link", disabled: !text, onClick: () => void copyText(text) },
    {
      label: "收藏",
      icon: "box",
      disabled: !msgId || !text,
      title: msgId && text ? "调用 favorite.add 收藏该消息文本" : "当前消息无可收藏文本（演示消息）",
      onClick: () => {
        if (!msgId || !text) return;
        addFavoriteNote({ title: text.slice(0, 24) || "消息收藏", content: text })
          .then(() => showMacToast("已收藏"))
          .catch((e: unknown) => showMacToast(errorText(e)));
      },
    },
    // 引用/回复输入在前端尚无对应桥/事件，禁用并说明，不 toast 假成功。
    { label: "引用", icon: "chat", disabled: true, title: "引用/回复输入尚未接入（无对应桥或事件）" },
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
    {
      label: "撤回",
      icon: "trash",
      danger: true,
      disabled: !canRecall,
      title: canRecall ? "调用 message.recall（受服务端时限/权限约束）" : "仅可撤回本人未撤回的消息",
      onClick: () => {
        if (!canRecall || !deps) return;
        runAction(deps.message.recall(convId, msgId), "已撤回");
      },
    },
  ];
}

// 对外导出统一归一化后的构建函数：所有菜单项都带显式 disabled 布尔。
export const buildChatRowMenu = withExplicitDisabled(buildChatRowMenuRaw);
export const buildContactMenu = withExplicitDisabled(buildContactMenuRaw);
export const buildFavMenu = withExplicitDisabled(buildFavMenuRaw);
export const buildMessageMenu = withExplicitDisabled(buildMessageMenuRaw);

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
      const deps = getService();
      const bubble = target.closest(".wx-msg__bubble");
      if (bubble) {
        e.preventDefault();
        showMacContextMenu(e.clientX, e.clientY, buildMessageMenu(bubble as HTMLElement, deps));
        return;
      }
      const fav = target.closest(".fav-card");
      if (fav) {
        e.preventDefault();
        showMacContextMenu(e.clientX, e.clientY, buildFavMenu(fav as HTMLElement));
        return;
      }
      const contact = target.closest(".contacts-person");
      if (contact) {
        e.preventDefault();
        showMacContextMenu(e.clientX, e.clientY, buildContactMenu(contact as HTMLElement, deps));
        return;
      }
      const chatRow = target.closest(".wx-list__body .wx-row");
      if (chatRow) {
        e.preventDefault();
        showMacContextMenu(e.clientX, e.clientY, buildChatRowMenu(chatRow as HTMLElement, deps));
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
