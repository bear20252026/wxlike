/**
 * 新桌面壳「会话列表」真实态视图（win/shell 专用，Wave 1 / B 路）。
 *
 * 只经 `win/service` barrel 取数与动作：
 *  - `useConversation()` 读快照（items/unreadTotal/query/loading/error/drafts）；
 *  - `svc.conversation.list(filter, query)` 初次加载 / 搜索 / 错误重试；
 *  - `setPinned` / `setMuted` / `readAll` 走 service 乐观更新 + 失败回滚，UI 只 toast 错误码；
 *  - 选中会话：`go('/chats/'+id)` + `svc.conversation.select(id)`。
 *
 * 演示态（`isDemoMode()`）由 `shell.tsx` 直接渲染 `win/data.ts` 的 CHATS，
 * 不经过本文件、不调任何真实 action。
 */
import { useEffect, useRef, useState } from "react";
import { Icon } from "../icons";
import { Avatar, Badge, Btn, IconButton, Menu, Search, useToast } from "../ui";
import { go } from "../router";
import { isMac } from "../platform";
import {
  useAuth,
  useConversation,
  useDesktopAppService,
  type Conversation,
} from "../service";
import { formatChatTime } from "./conversation-format";
import { sanitizeEmojiTokens } from "../pages/chat/emoji-token";
import {
  markAllConversationsRead,
  toggleConversationMuted,
  toggleConversationPinned,
} from "./conversation-actions";

/* ---------------- 列表头：搜索（250ms 防抖）+ 过滤 + 全部已读 + 新建 ---------------- */

/**
 * 会话过滤档位。真实桥 action 是 `messaging.conversations.list` 的 `filter` 参数
 * （桥 messaging.inc conversations_list 支持 all/unread/groups）；
 * service 门面 `conversation.setFilter` 只更新本地快照，必须再调 `conversation.list`
 * 才会真正按档位拉取，不能只 setFilter 不发请求。
 */
const CONV_FILTERS = [
  { id: "all", label: "全部" },
  { id: "unread", label: "未读" },
  { id: "groups", label: "群聊" },
] as const;

type ConvFilterId = (typeof CONV_FILTERS)[number]["id"];

function ConversationFilterBar() {
  const svc = useDesktopAppService();
  const conv = useConversation();

  const changeFilter = (filter: ConvFilterId) => {
    if (conv.filter === filter) return;
    // 先落本地快照（aria-pressed / 搜索防抖沿用），再带 filter 发真实 list。
    svc.conversation.setFilter(filter);
    void svc.conversation.list(filter, conv.query).catch(() => {
      // 错误已写入 conv.error，由列表错误态渲染（ServiceError.code + 重试）。
    });
  };

  return (
    <div
      role="group"
      aria-label="会话过滤"
      data-testid="wx-conv-filter-bar"
      style={{ display: "flex", gap: 4, padding: 2, borderRadius: 6, background: "var(--wx-bg-input)" }}
    >
      {CONV_FILTERS.map((f) => {
        const active = conv.filter === f.id;
        return (
          <button
            key={f.id}
            type="button"
            data-testid={`wx-conv-filter-${f.id}`}
            aria-pressed={active}
            onClick={() => changeFilter(f.id)}
            style={{
              flex: 1,
              height: 24,
              border: 0,
              borderRadius: 4,
              fontSize: 12,
              cursor: "pointer",
              background: active ? "var(--wx-brand)" : "transparent",
              color: active ? "#fff" : "var(--wx-text-secondary)",
            }}
          >
            {f.label}
          </button>
        );
      })}
    </div>
  );
}

export function RealChatsListHead() {
  const svc = useDesktopAppService();
  const conv = useConversation();
  const toast = useToast();
  const [q, setQ] = useState(conv.query);
  const headRef = useRef<HTMLDivElement | null>(null);

  // 搜索防抖：输入停止 250ms 后才发 list；卸载 / 连续输入时清理定时器。
  useEffect(() => {
    if (q === conv.query) return;
    const timer = window.setTimeout(() => {
      void svc.conversation.list(undefined, q).catch(() => {
        // 错误已写入 conv.error，由列表错误态渲染（ServiceError.code + 重试）。
      });
    }, 250);
    return () => window.clearTimeout(timer);
  }, [q, conv.query, svc]);

  // macOS 原生菜单 Cmd+F / main.tsx 会广播 wx:focus-search，这里负责聚焦输入框。
  useEffect(() => {
    const onFocusSearch = () => {
      headRef.current?.querySelector<HTMLInputElement>("input")?.focus();
    };
    window.addEventListener("wx:focus-search", onFocusSearch);
    return () => window.removeEventListener("wx:focus-search", onFocusSearch);
  }, []);

  return (
    <div
      ref={headRef}
      style={{ flex: "1 1 100%", minWidth: 0, display: "flex", flexDirection: "column", gap: 8 }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0 }}>
        <div style={{ flex: "1 1 0", minWidth: 0, display: "flex" }}>
          <Search placeholder="搜索" value={q} onChange={setQ} />
        </div>
        <IconButton
          icon="check"
          label="全部已读"
          title="全部已读"
          disabled={conv.unreadTotal === 0 || conv.loading}
          onClick={() => void markAllConversationsRead(svc, toast)}
        />
        <IconButton
          icon="plus"
          label="新建聊天"
          lg
          // 新建会话必须选人：跳通讯录，选中联系人后由 `conversation.ensure` 建/取会话
          // （桥里没有"空白会话"的概念，这里不做假的新建弹窗）。
          onClick={() => go("/contacts")}
        />
      </div>
      <ConversationFilterBar />
    </div>
  );
}

/* ---------------- 列表体：加载 / 错误 / 空态 / 行 ---------------- */

export function RealChatRows({ activeId }: { activeId?: string }) {
  const svc = useDesktopAppService();
  const conv = useConversation();
  const auth = useAuth();
  const toast = useToast();
  const [menu, setMenu] = useState<{ id: string; x: number; y: number } | null>(null);

  // 初次加载（刷新由错误态「重试」与搜索触发）。
  useEffect(() => {
    void svc.conversation.list().catch(() => {
      // 错误已写入 conv.error，由错误态渲染，不吞成空列表。
    });
  }, [svc]);

  const openMenu = (id: string, x: number, y: number) => setMenu({ id, x, y });
  const closeMenu = () => setMenu(null);

  if (conv.error && !conv.loading) {
    return (
      <ConversationErrorState
        code={conv.error.code}
        onRetry={() =>
          void svc.conversation.list(conv.filter, conv.query).catch(() => {
            // 重试结果仍由 conv.error / items 驱动渲染。
          })
        }
      />
    );
  }

  if (conv.loading && conv.items.length === 0) {
    return <ConversationSkeleton />;
  }

  if (conv.items.length === 0) {
    return <ConversationEmptyState query={conv.query} signedOut={auth.phase === "signed_out"} />;
  }

  const menuConv = menu ? conv.items.find((c) => c.conv_id === menu.id) : undefined;

  return (
    <>
      {conv.items.map((c) => (
        <ConversationRow
          key={c.conv_id}
          conv={c}
          draftText={conv.drafts[c.conv_id] || c.draft || ""}
          active={activeId === c.conv_id}
          onSelect={() => {
            go(`/chats/${c.conv_id}`);
            svc.conversation.select(c.conv_id);
          }}
          onMenu={(x, y) => openMenu(c.conv_id, x, y)}
        />
      ))}

      <Menu
        open={menu !== null}
        x={menu?.x}
        y={menu?.y}
        onClose={closeMenu}
        items={
          menuConv
            ? [
                {
                  label: menuConv.pinned ? "取消置顶" : "置顶会话",
                  icon: "pin",
                  onClick: () => void toggleConversationPinned(svc, toast, menuConv),
                },
                {
                  label: menuConv.muted ? "取消免打扰" : "消息免打扰",
                  icon: "mute",
                  onClick: () => void toggleConversationMuted(svc, toast, menuConv),
                },
              ]
            : []
        }
      />
    </>
  );
}

function ConversationRow({
  conv,
  draftText,
  active,
  onSelect,
  onMenu,
}: {
  conv: Conversation;
  draftText: string;
  active: boolean;
  onSelect: () => void;
  onMenu: (x: number, y: number) => void;
}) {
  const avatar = rowAvatar(conv);
  return (
    <div
      className={"wx-row" + (active ? " wx-row--brand" : "")}
      aria-selected={active}
      data-conv-id={conv.conv_id}
      role="button"
      tabIndex={0}
      onClick={onSelect}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onSelect();
        }
      }}
      onContextMenu={(e) => {
        // macOS 由 win/macos/context-menu.tsx 原生委托接管（本轮禁改）；
        // Windows/Web 在这里提供列表内右键菜单。
        if (isMac) return;
        e.preventDefault();
        onMenu(e.clientX, e.clientY);
      }}
    >
      {avatar}
      <div className="wx-row__main">
        <div className="wx-row__top">
          <span className="wx-row__name">{conv.title}</span>
          {conv.muted && <Icon name="mute" size={13} />}
          {conv.last_at_ms && <span className="wx-row__time">{formatChatTime(conv.last_at_ms)}</span>}
        </div>
        {(conv.last_preview || draftText) && (
          <div className="wx-row__sub">
            {draftText && <span style={{ color: "var(--wx-danger)" }}>[草稿]</span>}
            {/* 会话列表预览是纯文本行：[emoji:0xx] 降级为 [表情]，不内联图片。 */}
            {sanitizeEmojiTokens(conv.last_preview)}
          </div>
        )}
      </div>
      {conv.unread > 0 && <Badge value={conv.unread} />}
      <button
        type="button"
        className="wx-iconbtn"
        aria-label="会话操作"
        title="更多操作"
        style={{ flex: "0 0 auto", opacity: 0.55 }}
        onClick={(e) => {
          e.stopPropagation();
          const r = e.currentTarget.getBoundingClientRect();
          onMenu(r.right - 150, r.bottom + 4);
        }}
      >
        <Icon name="more" size={16} />
      </button>
    </div>
  );
}

function rowAvatar(conv: Conversation) {
  if (conv.kind === "official" || conv.kind === "service") {
    return <Avatar name="公" size={40} radius={4} />;
  }
  if (conv.kind === "file") {
    return <Avatar name="传" size={40} radius={4} />;
  }
  return <Avatar name={conv.title} size={40} radius={4} />;
}

/* ---------------- 加载骨架（复用 .wx-row 几何，真实 DOM） ---------------- */

function ConversationSkeleton() {
  return (
    <>
      {Array.from({ length: 6 }).map((_, i) => (
        <div className="wx-row" key={i} aria-hidden="true" style={{ cursor: "default" }}>
          <div
            className="wx-avatar wx-avatar--40"
            style={{ background: "var(--wx-bg-input-plain)" }}
          />
          <div className="wx-row__main">
            <div
              style={{ height: 12, width: "42%", borderRadius: 4, background: "var(--wx-bg-input-plain)" }}
            />
            <div
              style={{ height: 10, width: "72%", borderRadius: 4, background: "var(--wx-bg-input-plain)" }}
            />
          </div>
        </div>
      ))}
    </>
  );
}

/* ---------------- 错误态（ServiceError.code + 重试） ---------------- */

function ConversationErrorState({ code, onRetry }: { code: string; onRetry: () => void }) {
  return (
    <div
      data-testid="wx-conv-error"
      style={{ padding: "28px 16px", textAlign: "center", color: "var(--wx-text-secondary)", fontSize: 13 }}
    >
      <Icon name="info" size={36} strokeWidth={1.2} style={{ color: "var(--wx-text-tertiary)" }} />
      <div style={{ marginTop: 10 }}>会话列表加载失败</div>
      <div
        data-testid="wx-conv-error-code"
        style={{ marginTop: 4, fontSize: 12, color: "var(--wx-danger)", fontFamily: "monospace" }}
      >
        {code}
      </div>
      <Btn size="sm" variant="primary" style={{ marginTop: 12 }} onClick={onRetry}>
        重试
      </Btn>
    </div>
  );
}

/* ---------------- 空态（搜索无结果 / 未登录 / 没有会话） ---------------- */

function ConversationEmptyState({ query, signedOut }: { query: string; signedOut: boolean }) {
  if (query.trim()) {
    return (
      <div
        data-testid="wx-conv-empty"
        style={{ padding: "28px 16px", textAlign: "center", color: "var(--wx-text-tertiary)", fontSize: 13 }}
      >
        <Icon name="search" size={36} strokeWidth={1.2} />
        <div style={{ marginTop: 10 }}>没有找到相关会话</div>
      </div>
    );
  }

  if (signedOut) {
    return (
      <div
        data-testid="wx-conv-empty"
        style={{ padding: "28px 16px", textAlign: "center", color: "var(--wx-text-tertiary)", fontSize: 13 }}
      >
        <Icon name="lock" size={36} strokeWidth={1.2} />
        <div style={{ marginTop: 10, color: "var(--wx-text-secondary)" }}>未登录</div>
        <div style={{ marginTop: 4, fontSize: 12 }}>登录后即可查看会话</div>
        <Btn size="sm" variant="primary" style={{ marginTop: 12 }} onClick={() => go("/login")}>
          去登录
        </Btn>
      </div>
    );
  }

  return (
    <div
      data-testid="wx-conv-empty"
      style={{ padding: "28px 16px", textAlign: "center", color: "var(--wx-text-tertiary)", fontSize: 13 }}
    >
      <Icon name="chat" size={36} strokeWidth={1.2} />
      <div style={{ marginTop: 10 }}>没有会话</div>
    </div>
  );
}
