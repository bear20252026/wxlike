import { useEffect, useState, type ReactNode } from "react";
import { Icon } from "./icons";
import { Avatar, Badge, IconButton, Search } from "./ui";
import { go, useRoute } from "./router";
import { isTauri, winControl, winState } from "./bridge";
import { invokeHost, isMac } from "./platform";
import { CHATS } from "./data";
import { isDemoMode } from "./demo";
import { useAuth, useConversation } from "./service";
import { RealChatRows, RealChatsListHead } from "./shell/conversation-list";
import type { AccountInfo } from "./service/app-service";

/* ---------------- title bar ---------------- */
export function TitleBar({ title }: { title?: string }) {
  const [pinned, setPinned] = useState(false);
  const [maxed, setMaxed] = useState(false);

  useEffect(() => {
    winState().then((s) => {
      if (s) {
        setPinned(s.pinned);
        setMaxed(s.maximized);
      }
    });
  }, []);

  // macOS：双击标题栏走原生 zoom（Rust win_control "zoom" → tao zoom）；
  // Windows/Web 保持最大化切换。
  const onTitleDoubleClick = () => {
    if (isMac) {
      void invokeHost("win_control", { action: "zoom" });
    } else {
      void winControl("maximize");
    }
  };

  return (
    <div className={"wx-titlebar" + (isMac ? " wx-titlebar--mac" : "")} data-tauri-drag-region>
      <div className="wx-titlebar__drag" data-tauri-drag-region onDoubleClick={onTitleDoubleClick} />
      {title && <div className="wx-titlebar__center">{title}</div>}
      {/* macOS 右侧 Windows 风格 pin/min/max/close 按钮组直接不渲染（不是 display:none），
          窗口控件由系统 traffic lights 与原生菜单承担。 */}
      {!isMac && (
        <div className="wx-winbtns">
          <button
            type="button"
            className="wx-winbtn"
            aria-label="置顶"
            aria-pressed={pinned}
            title={pinned ? "取消置顶" : "置顶窗口"}
            onClick={async () => {
              setPinned(!pinned);
              await winControl("pin", !pinned);
            }}
          >
            <Icon name="pin" size={15} />
          </button>
          <button type="button" className="wx-winbtn" aria-label="最小化" title="最小化" onClick={() => winControl("minimize")}>
            <Icon name="minimize" size={15} />
          </button>
          <button type="button" className="wx-winbtn" aria-label="最大化" title={maxed ? "向下还原" : "最大化"} onClick={async () => { setMaxed(!maxed); await winControl("maximize"); }}>
            <Icon name={maxed ? "restore" : "maximize"} size={13} />
          </button>
          <button type="button" className="wx-winbtn wx-winbtn--close" aria-label="关闭" title="关闭" onClick={() => winControl("close")}>
            <Icon name="close" size={15} />
          </button>
        </div>
      )}
    </div>
  );
}

/* ---------------- rail ---------------- */
const RAIL = [
  { id: "chats", icon: "chat", label: "聊天", badge: 2 },
  { id: "contacts", icon: "contacts", label: "通讯录" },
  { id: "favorites", icon: "box", label: "收藏" },
  { id: "discover", icon: "compass", label: "发现", dot: true },
];

/**
 * 真实态 Rail 头像：优先 auth.account.avatar 图片；缺头像或图片加载失败时
 * 回退到昵称首字母占位（Avatar 自带首字符 + 底色，不是灰块假图）。
 * 不使用任何硬编码演示昵称。
 */
function RailAccountAvatar({ account }: { account: AccountInfo | null }) {
  const [imgFailed, setImgFailed] = useState(false);
  const name = account?.name || account?.user_id || "我";
  const src = account?.avatar;
  if (src && !imgFailed) {
    return (
      <img
        src={src}
        alt={name}
        title={name}
        width={40}
        height={40}
        onError={() => setImgFailed(true)}
        style={{ width: 40, height: 40, borderRadius: 4, objectFit: "cover", display: "block" }}
      />
    );
  }
  return <Avatar name={name} size={40} radius={4} />;
}

export function Rail({ active }: { active: string }) {
  const route = useRoute();
  const [, setTick] = useState(0);
  const conv = useConversation();
  const auth = useAuth();
  const demo = isDemoMode();
  return (
    <nav className="wx-rail" aria-label="主导航">
      <div className="wx-rail__avatar">
        {demo ? (
          // 演示态保留既有视觉基线（硬编码 Bear）；真实态必须走 auth.account。
          <Avatar name="Bear" size={40} radius={4} />
        ) : (
          <RailAccountAvatar account={auth.account} />
        )}
      </div>
      {RAIL.map((r) => {
        // 演示态保持 fixture 徽标（基线像素一致）；真实态聊天徽标取未读总数，为 0 时隐藏。
        const badge = r.id === "chats" ? (demo ? 2 : conv.unreadTotal) : r.badge;
        return (
        <button
          key={r.id}
          type="button"
          className="wx-rail__item"
          aria-selected={active === r.id}
          aria-label={r.label}
          title={r.label}
          onClick={() => { go(`/${r.id}`); setTick((t) => t + 1); }}
        >
          <Icon name={r.icon} size={23} strokeWidth={1.5} />
          {badge != null && badge > 0 && <span className="wx-rail__badge">{badge}</span>}
          {r.dot && <span className="wx-rail__dot" />}
        </button>
        );
      })}
      <div className="wx-rail__spacer" />
      <button type="button" className="wx-rail__item" aria-label="手机" title="手机" onClick={() => go("/chats")}>
        <Icon name="phone" size={21} strokeWidth={1.5} />
      </button>
      <button type="button" className="wx-rail__item" aria-label="更多" title="更多" onClick={() => go("/settings")}>
        <Icon name="menu" size={20} strokeWidth={1.6} />
      </button>
      <span style={{ width: 2, height: 18, borderRadius: 1, background: "var(--wx-brand)", marginTop: 4 }} />
      <span className="wx-tiny" style={{ position: "absolute", left: 0, right: 0, bottom: 28, textAlign: "center", fontSize: 9, display: route.path.startsWith("/settings") ? "none" : "none" }}>
        {isTauri() ? "desktop" : "web"}
      </span>
    </nav>
  );
}

/* ---------------- list column ---------------- */
export function ListColumn({
  head,
  children,
  footer,
}: {
  head?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
}) {
  return (
    <section className="wx-list" aria-label="列表">
      {head && <div className="wx-list__head">{head}</div>}
      <div className="wx-list__body">{children}</div>
      {footer}
    </section>
  );
}

export function ChatsListHead() {
  // 演示态：保持基线 DOM/class（fixture 预览），不接真实 action。
  if (isDemoMode()) {
    return (
      <>
        <Search placeholder="搜索" />
        <IconButton icon="plus" label="新建聊天" lg onClick={() => undefined} />
      </>
    );
  }
  return <RealChatsListHead />;
}

export function ChatRows({ activeId }: { activeId?: string }) {
  // 演示态：继续用 win/data.ts 的 CHATS 渲染，DOM/class 与 Wave 1 基线一致，且不调真实 action。
  if (isDemoMode()) {
    return (
      <>
        <div style={{ padding: "4px 16px 10px", fontSize: 12, color: "var(--wx-text-secondary)", display: "flex", gap: 6, alignItems: "center" }}>
          <Icon name="download" size={13} />
          正在从手机导入最近的聊天记录
        </div>
        {CHATS.map((c) => (
          <div
            key={c.id}
            className={"wx-row" + (activeId === c.id ? " wx-row--brand" : "")}
            aria-selected={activeId === c.id}
            role="button"
            tabIndex={0}
            onClick={() => go(`/chats/${c.id}`)}
          >
            {c.type === "official" ? (
              <Avatar name="公" size={40} radius={4} />
            ) : c.type === "file" ? (
              <Avatar name="传" size={40} radius={4} />
            ) : (
              <Avatar name={c.name} size={40} radius={4} />
            )}
            <div className="wx-row__main">
              <div className="wx-row__top">
                <span className="wx-row__name">{c.name}</span>
                {c.muted && <Icon name="mute" size={13} />}
                {c.time && <span className="wx-row__time">{c.time}</span>}
              </div>
              {c.preview && (
                <div className="wx-row__sub">
                  {c.draft && <span style={{ color: "var(--wx-danger)" }}>[草稿]</span>}
                  {c.preview}
                </div>
              )}
            </div>
            {c.unread != null && <Badge value={c.unread} />}
          </div>
        ))}
      </>
    );
  }
  return <RealChatRows activeId={activeId} />;
}

/* ---------------- app shell ---------------- */
export function AppShell({
  rail,
  active,
  pane,
  list,
  children,
  title,
  frameless = true,
}: {
  rail?: boolean;
  active: string;
  pane: "list" | "content";
  list: ReactNode;
  children: ReactNode;
  title?: string;
  frameless?: boolean;
}) {
  return (
    <div className="wx-app" data-frameless={frameless}>
      <TitleBar title={title} />
      <div className="wx-body" data-pane={pane}>
        {rail !== false && <Rail active={active} />}
        {list}
        {children}
      </div>
    </div>
  );
}
