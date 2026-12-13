import { useEffect, useState } from "react";
import { Icon } from "../icons";
import { Avatar } from "../ui";
import { CHATS } from "../data";
import { go } from "../router";
import { winControl } from "../bridge";
import { useBreakpoint } from "../theme";
import { isMac } from "../platform";
import { hostNotify } from "../macos/host";
import { MacSheet } from "../macos/MacSheet";
import { isDemoMode } from "../demo";
import { getWinCoreClient, useConversation, useDesktopAppService } from "../service";
import { createWinBridgeApi } from "../service/app-service";
import { IncomingMessageNotifier, type NotifyCard } from "./notification-pipeline";
import { sanitizeEmojiTokens } from "./chat/emoji-token";
import { SecondaryEmpty, SecondaryError, SecondaryLoading } from "./discover/secondary-ui";
// 副作用挂载 macOS 全局集成（右键菜单/滑动返回/Dock badge/拖拽/通知点击）。
import "../macos/integration";

/**
 * G5 通知与悬浮窗组（参考 34 桌面通知 / 31 悬浮窗）。
 * - NotificationLayer：右下角系统通知卡，?notify=1 出现，2.5s 自动消失，可手动关闭。
 * - FloatingWindow：/float 独立小窗，320 宽、紧凑标题栏、快捷入口 + 悬浮会话列表。
 * - ImagePreview：占位导出，具体实现交给聊天组（G2）。
 */

const OVERLAY_CSS = `
.wx-float-row:hover{background:var(--wx-bg-hover);}
.wx-float-quick:hover{background:var(--wx-bg-hover);color:var(--wx-text-primary);}
.wx-float-expand:hover{background:var(--wx-bg-hover);}
.wx-notify-close:hover{background:var(--wx-bg-hover);color:var(--wx-text-primary);}
`;

/* ---------------- 34 右下角系统通知卡 ---------------- */
export function NotificationLayer({ open }: { open?: boolean }) {
  const [visible, setVisible] = useState(false);
  const demo = isDemoMode();
  const { cards, dismissCard, openConv } = useIncomingNotifications();

  useEffect(() => {
    if (!open) {
      setVisible(false);
      return;
    }
    setVisible(true);
    // 仅演示态伪造系统通知（?notify=1 截图基线）；真实态没有通知数据源，
    // 不调 hostNotify、不伪造“新消息”条目，只渲染未接入空态。
    if (demo && isMac) void hostNotify("WxLike", "你有一条新的会话消息，点击查看（演示通知）");
    const timer = window.setTimeout(() => setVisible(false), 2500);
    return () => window.clearTimeout(timer);
  }, [open, demo]);

  // 真实态：入站消息管线卡片（数据来自 svc.message 事件流投影）；无消息时不渲染任何占位/假条目。
  if (!demo) {
    if (cards.length === 0) return null;
    return (
      <div
        data-testid="notify-stack"
        style={{
          position: "fixed", right: 16, bottom: 16, zIndex: 120,
          display: "flex", flexDirection: "column", gap: 8,
          width: 340, maxWidth: "calc(100vw - 32px)",
        }}
      >
        {cards.map((card) => (
          <RealNotifyCard key={card.key} card={card} onDismiss={dismissCard} onOpen={openConv} />
        ))}
      </div>
    );
  }

  if (!visible) return null;

  return (
    <div
      role="status"
      aria-live="polite"
      onClick={() => {
        setVisible(false);
        go("/chats");
      }}
      style={{
        position: "fixed", right: 16, bottom: 16, width: 340, maxWidth: "calc(100vw - 32px)",
        zIndex: 120, background: "var(--wx-bg-card)", border: "1px solid var(--wx-border-divider)",
        borderRadius: 10, boxShadow: "var(--wx-shadow-modal)", padding: "12px 12px 12px 14px",
        display: "flex", gap: 10, cursor: "default",
      }}
    >
      <span
        style={{
          width: 36, height: 36, borderRadius: 8, flex: "0 0 auto",
          background: "var(--wx-brand)", color: "#fff", display: "grid", placeItems: "center",
        }}
      >
        <Icon name="chat" size={19} />
      </span>
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <span style={{ fontSize: 13, fontWeight: 600, color: "var(--wx-text-primary)" }}>WxLike</span>
          <span style={{ fontSize: 11, color: "var(--wx-text-tertiary)" }}>现在</span>
          <span style={{ flex: 1 }} />
          <button
            type="button"
            className="wx-notify-close"
            aria-label="关闭通知"
            onClick={(e) => {
              e.stopPropagation();
              setVisible(false);
            }}
            style={{
              width: 22, height: 22, border: 0, borderRadius: 4, background: "transparent",
              color: "var(--wx-text-tertiary)", display: "grid", placeItems: "center", cursor: "default",
            }}
          >
            <Icon name="close" size={13} />
          </button>
        </div>
        <div style={{ fontSize: 13, fontWeight: 500, color: "var(--wx-text-primary)", marginTop: 3 }}>
          新消息
        </div>
        <div
          style={{
            fontSize: 12, color: "var(--wx-text-secondary)", marginTop: 2, lineHeight: "17px",
            overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
          }}
        >
          你有一条新的会话消息，点击查看（演示通知）。
        </div>
      </div>
    </div>
  );
}

/* ---------------- 真实态入站消息通知管线（缺口8） ---------------- */

/**
 * 订阅 svc.message / svc.conversation 事件流，经 IncomingMessageNotifier 决策后
 * 产出应用内通知卡。演示态不挂载（避免把 fixture 当真实消息）。
 */
function useIncomingNotifications() {
  const svc = useDesktopAppService();
  const [cards, setCards] = useState<NotifyCard[]>([]);

  useEffect(() => {
    if (isDemoMode()) return;
    const notifier = new IncomingMessageNotifier({
      messageStore: svc.message,
      conversationStore: svc.conversation,
      notifySystem: (title, body) =>
        createWinBridgeApi(getWinCoreClient()).notificationShow(title, body),
      isFocused: () => (typeof document !== "undefined" ? document.hasFocus() : true),
      onCard: (card) => setCards((prev) => [...prev.slice(-2), card]),
    });
    notifier.start();
    return () => notifier.stop();
  }, [svc]);

  const dismissCard = (key: string) => setCards((prev) => prev.filter((c) => c.key !== key));
  const openConv = (convId: string) => {
    setCards((prev) => prev.filter((c) => c.convId !== convId));
    go(`/chats/${convId}`);
  };
  return { cards, dismissCard, openConv };
}

function RealNotifyCard({
  card,
  onDismiss,
  onOpen,
}: {
  card: NotifyCard;
  onDismiss: (key: string) => void;
  onOpen: (convId: string) => void;
}) {
  useEffect(() => {
    const timer = window.setTimeout(() => onDismiss(card.key), 8000);
    return () => window.clearTimeout(timer);
  }, [card.key, onDismiss]);

  return (
    <div
      role="status"
      aria-live="polite"
      data-testid="notify-card"
      data-conv-id={card.convId}
      onClick={() => onOpen(card.convId)}
      style={{
        background: "var(--wx-bg-card)", border: "1px solid var(--wx-border-divider)",
        borderRadius: 10, boxShadow: "var(--wx-shadow-modal)", padding: "12px 12px 12px 14px",
        display: "flex", gap: 10, cursor: "pointer",
      }}
    >
      <span
        style={{
          width: 36, height: 36, borderRadius: 8, flex: "0 0 auto",
          background: "var(--wx-brand)", color: "#fff", display: "grid", placeItems: "center",
        }}
      >
        <Icon name="chat" size={19} />
      </span>
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <span style={{ fontSize: 13, fontWeight: 600, color: "var(--wx-text-primary)" }}>{card.title}</span>
          <span style={{ fontSize: 11, color: "var(--wx-text-tertiary)" }}>现在</span>
          <span style={{ flex: 1 }} />
          <button
            type="button"
            className="wx-notify-close"
            aria-label="关闭通知"
            onClick={(e) => {
              e.stopPropagation();
              onDismiss(card.key);
            }}
            style={{
              width: 22, height: 22, border: 0, borderRadius: 4, background: "transparent",
              color: "var(--wx-text-tertiary)", display: "grid", placeItems: "center", cursor: "default",
            }}
          >
            <Icon name="close" size={13} />
          </button>
        </div>
        <div
          style={{
            fontSize: 13, fontWeight: 500, color: "var(--wx-text-primary)", marginTop: 3,
            overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
          }}
        >
          {card.body}
        </div>
        {!card.systemDelivered && (
          <div data-testid="notify-system-failed" style={{ fontSize: 11, color: "var(--wx-text-warning, #b7791f)", marginTop: 3 }}>
            系统通知未送达，仅应用内提醒{card.systemError ? `：${card.systemError}` : ""}
          </div>
        )}
      </div>
    </div>
  );
}

/* ---------------- 图片预览占位（交 G2） ---------------- */
export function ImagePreview({ open }: { open?: boolean }) {
  if (!open) return null;
  return (
    <MacSheet open onClose={() => undefined} title="图片预览" width={520} height={380} ariaLabel="图片预览">
      <div
        style={{
          flex: 1,
          minHeight: 0,
          display: "grid",
          placeItems: "center",
          color: "var(--wx-text-tertiary)",
          fontSize: 13,
        }}
      >
        图片预览由聊天组（G2）实现
      </div>
    </MacSheet>
  );
}

/* ---------------- 31 悬浮窗（/float，320 宽小窗） ---------------- */
const QUICK_ENTRIES = [
  { id: "chats", label: "聊天", icon: "chat" },
  { id: "contacts", label: "通讯录", icon: "contacts" },
  { id: "favorites", label: "收藏", icon: "box" },
  { id: "discover", label: "发现", icon: "compass" },
];

export function FloatingWindow() {
  // 演示态：原 fixture 悬浮窗（DOM/class 不变）；真实态：conversation.list 投影。
  if (!isDemoMode()) return <FloatingWindowReal />;
  return <FloatingWindowDemo />;
}

function FloatingWindowDemo() {
  const { bp } = useBreakpoint();
  const compact = bp === "mini" || bp === "compact";

  return (
    <div
      style={{
        position: "fixed", inset: 0, overflow: "hidden",
        background:
          "radial-gradient(1200px 820px at 72% 16%, #33629f 0%, #1e3c6d 46%, #12233f 100%)",
      }}
    >
      <style>{OVERLAY_CSS}</style>

      <div
        style={{
          position: "absolute",
          left: compact ? 12 : "18%",
          top: compact ? 12 : "6%",
          width: 320,
          maxWidth: "calc(100vw - 24px)",
          maxHeight: "calc(100vh - 24px)",
          background: "var(--wx-bg-card)",
          borderRadius: 12,
          boxShadow: "var(--wx-shadow-window)",
          border: "1px solid var(--wx-border-divider)",
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
        }}
      >
        {/* 紧凑标题栏 */}
        <div
          data-tauri-drag-region
          style={{
            height: 32, flex: "0 0 32px", display: "flex", alignItems: "center", gap: 7,
            padding: "0 6px 0 10px", background: "var(--wx-bg-titlebar)",
            borderBottom: "1px solid var(--wx-border-divider)",
          }}
        >
          <span
            style={{
              width: 18, height: 18, borderRadius: 5, flex: "0 0 auto",
              background: "var(--wx-brand)", color: "#fff", display: "grid", placeItems: "center",
            }}
          >
            <Icon name="chat" size={11} />
          </span>
          <span style={{ fontSize: 12, color: "var(--wx-text-secondary)", flex: 1, whiteSpace: "nowrap" }}>
            WxLike 悬浮窗
          </span>
          <button
            type="button"
            className="wx-iconbtn"
            style={{ width: 24, height: 24 }}
            aria-label="置顶"
            title="置顶"
            onClick={() => void winControl("pin", true)}
          >
            <Icon name="pin" size={13} />
          </button>
          <button
            type="button"
            className="wx-iconbtn"
            style={{ width: 24, height: 24 }}
            aria-label="最小化"
            title="最小化"
            onClick={() => void winControl("minimize")}
          >
            <Icon name="minimize" size={13} />
          </button>
          <button
            type="button"
            className="wx-iconbtn"
            style={{ width: 24, height: 24 }}
            aria-label="关闭"
            title="关闭"
            onClick={() => void winControl("close")}
          >
            <Icon name="close" size={13} />
          </button>
        </div>

        {/* 快捷入口 */}
        <div style={{ display: "grid", gridTemplateColumns: "repeat(4, 1fr)", borderBottom: "1px solid var(--wx-border-divider)" }}>
          {QUICK_ENTRIES.map((q) => (
            <button
              key={q.id}
              type="button"
              className="wx-float-quick"
              onClick={() => go(`/${q.id}`)}
              style={{
                height: 54, border: 0, background: "transparent", cursor: "default", fontFamily: "inherit",
                display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "center", gap: 4,
                color: "var(--wx-text-secondary)",
              }}
            >
              <Icon name={q.icon} size={19} />
              <span style={{ fontSize: 11 }}>{q.label}</span>
            </button>
          ))}
        </div>

        {/* 悬浮会话列表 */}
        <div style={{ flex: 1, minHeight: 0, overflowY: "auto", padding: "4px 0" }}>
          {CHATS.slice(0, 7).map((c) => (
            <div
              key={c.id}
              className="wx-float-row"
              role="button"
              tabIndex={0}
              onClick={() => go(`/chats/${c.id}`)}
              style={{ display: "flex", alignItems: "center", gap: 9, padding: "7px 12px", cursor: "default" }}
            >
              <Avatar name={c.name} size={32} radius={4} />
              <div style={{ flex: 1, minWidth: 0 }}>
                <div style={{ display: "flex", alignItems: "baseline", gap: 6 }}>
                  <span
                    style={{
                      fontSize: 13, fontWeight: 500, color: "var(--wx-text-primary)",
                      overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
                    }}
                  >
                    {c.name}
                  </span>
                  {c.time && (
                    <span style={{ fontSize: 10, color: "var(--wx-text-tertiary)", marginLeft: "auto", flex: "0 0 auto" }}>
                      {c.time}
                    </span>
                  )}
                </div>
                <div
                  style={{
                    fontSize: 11, color: "var(--wx-text-secondary)", marginTop: 2,
                    overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
                  }}
                >
                  {sanitizeEmojiTokens(c.preview) || "暂无消息"}
                </div>
              </div>
              {c.unread != null && <span className="wx-badge">{c.unread}</span>}
            </div>
          ))}
        </div>

        {/* 底部展开主窗口 */}
        <div style={{ flex: "0 0 auto", padding: "8px 10px 10px", borderTop: "1px solid var(--wx-border-divider)" }}>
          <button
            type="button"
            className="wx-float-expand"
            onClick={() => go("/chats")}
            style={{
              width: "100%", height: 30, borderRadius: 6,
              border: "1px solid var(--wx-border-strong)", background: "var(--wx-bg-card)",
              color: "var(--wx-text-primary)", fontSize: 12, fontFamily: "inherit", cursor: "default",
            }}
          >
            展开主窗口
          </button>
        </div>
      </div>
    </div>
  );
}

/* ---------------- 31 悬浮窗（真实态：conversation.list） ---------------- */
function formatFloatTime(ms: string): string {
  const n = Number(ms);
  if (!Number.isFinite(n) || n <= 0) return "";
  const d = new Date(n);
  const now = new Date();
  if (d.toDateString() === now.toDateString()) {
    return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  }
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

function FloatingWindowReal() {
  const { bp } = useBreakpoint();
  const compact = bp === "mini" || bp === "compact";
  const conv = useConversation();
  const svc = useDesktopAppService();

  useEffect(() => {
    if (!conv.loaded && !conv.loading) void svc.conversation.list();
    // 仅挂载时拉取一次；store 后续由会话域更新。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <div
      style={{
        position: "fixed", inset: 0, overflow: "hidden",
        background:
          "radial-gradient(1200px 820px at 72% 16%, #33629f 0%, #1e3c6d 46%, #12233f 100%)",
      }}
    >
      <style>{OVERLAY_CSS}</style>

      <div
        style={{
          position: "absolute",
          left: compact ? 12 : "18%",
          top: compact ? 12 : "6%",
          width: 320,
          maxWidth: "calc(100vw - 24px)",
          maxHeight: "calc(100vh - 24px)",
          background: "var(--wx-bg-card)",
          borderRadius: 12,
          boxShadow: "var(--wx-shadow-window)",
          border: "1px solid var(--wx-border-divider)",
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
        }}
      >
        <div
          data-tauri-drag-region
          style={{
            height: 32, flex: "0 0 32px", display: "flex", alignItems: "center", gap: 7,
            padding: "0 6px 0 10px", background: "var(--wx-bg-titlebar)",
            borderBottom: "1px solid var(--wx-border-divider)",
          }}
        >
          <span
            style={{
              width: 18, height: 18, borderRadius: 5, flex: "0 0 auto",
              background: "var(--wx-brand)", color: "#fff", display: "grid", placeItems: "center",
            }}
          >
            <Icon name="chat" size={11} />
          </span>
          <span style={{ fontSize: 12, color: "var(--wx-text-secondary)", flex: 1, whiteSpace: "nowrap" }}>
            WxLike 悬浮窗
          </span>
          <button type="button" className="wx-iconbtn" style={{ width: 24, height: 24 }} aria-label="置顶" title="置顶" onClick={() => void winControl("pin", true)}>
            <Icon name="pin" size={13} />
          </button>
          <button type="button" className="wx-iconbtn" style={{ width: 24, height: 24 }} aria-label="最小化" title="最小化" onClick={() => void winControl("minimize")}>
            <Icon name="minimize" size={13} />
          </button>
          <button type="button" className="wx-iconbtn" style={{ width: 24, height: 24 }} aria-label="关闭" title="关闭" onClick={() => void winControl("close")}>
            <Icon name="close" size={13} />
          </button>
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "repeat(4, 1fr)", borderBottom: "1px solid var(--wx-border-divider)" }}>
          {QUICK_ENTRIES.map((q) => (
            <button
              key={q.id}
              type="button"
              className="wx-float-quick"
              onClick={() => go(`/${q.id}`)}
              style={{
                height: 54, border: 0, background: "transparent", cursor: "default", fontFamily: "inherit",
                display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "center", gap: 4,
                color: "var(--wx-text-secondary)",
              }}
            >
              <Icon name={q.icon} size={19} />
              <span style={{ fontSize: 11 }}>{q.label}</span>
            </button>
          ))}
        </div>

        <div style={{ flex: 1, minHeight: 0, overflowY: "auto", padding: "4px 0" }}>
          {conv.loading && conv.items.length === 0 ? (
            <SecondaryLoading text="正在加载会话…" />
          ) : conv.error ? (
            <SecondaryError error={conv.error} onRetry={() => void svc.conversation.list()} />
          ) : conv.items.length === 0 ? (
            <SecondaryEmpty text="暂无会话" />
          ) : (
            conv.items.slice(0, 7).map((c) => (
              <div
                key={c.conv_id}
                className="wx-float-row"
                role="button"
                tabIndex={0}
                onClick={() => {
                  svc.conversation.select(c.conv_id);
                  go(`/chats/${c.conv_id}`);
                }}
                style={{ display: "flex", alignItems: "center", gap: 9, padding: "7px 12px", cursor: "default" }}
              >
                <Avatar name={c.title} size={32} radius={4} />
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ display: "flex", alignItems: "baseline", gap: 6 }}>
                    <span style={{ fontSize: 13, fontWeight: 500, color: "var(--wx-text-primary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                      {c.title}
                    </span>
                    {formatFloatTime(c.last_at_ms) && (
                      <span style={{ fontSize: 10, color: "var(--wx-text-tertiary)", marginLeft: "auto", flex: "0 0 auto" }}>
                        {formatFloatTime(c.last_at_ms)}
                      </span>
                    )}
                  </div>
                  <div style={{ fontSize: 11, color: "var(--wx-text-secondary)", marginTop: 2, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    {c.last_preview || c.draft || "暂无消息"}
                  </div>
                </div>
                {c.unread > 0 && <span className="wx-badge">{c.unread}</span>}
              </div>
            ))
          )}
        </div>

        <div style={{ flex: "0 0 auto", padding: "8px 10px 10px", borderTop: "1px solid var(--wx-border-divider)" }}>
          <button
            type="button"
            className="wx-float-expand"
            onClick={() => go("/chats")}
            style={{
              width: "100%", height: 30, borderRadius: 6,
              border: "1px solid var(--wx-border-strong)", background: "var(--wx-bg-card)",
              color: "var(--wx-text-primary)", fontSize: 12, fontFamily: "inherit", cursor: "default",
            }}
          >
            展开主窗口
          </button>
        </div>
      </div>
    </div>
  );
}
