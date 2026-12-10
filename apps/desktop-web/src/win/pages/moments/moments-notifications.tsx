/**
 * 朋友圈通知中心（R42-A4）。
 *
 * 真实链路：notification.list / notification.read（dispatch.inc 把 notification.*
 * 路由到 g05_content_router → POST /api/v1/content/actions/notification.*，
 * 服务端 crates/features/content/src/notifications.rs 已装配，游标 before_seq + unread_count）。
 *
 * 诚实边界：
 * - 桥/服务端返回 NOT_IMPLEMENTED 时，渲染统一「当前版本未实现」说明，绝不造假通知；
 * - 加载/空/错误/分页齐全；「全部已读」必须带最新 seq（服务端要求 up_to_seq 或 ids）。
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { Icon } from "../../icons";
import { Btn, Modal } from "../../ui";
import { ServiceError } from "../../service";
import { listNotifications, markNotificationsRead, type MomentNotification } from "./moments-api";
import { MomIcon } from "./moments-icons";
import { SecondaryEmpty, SecondaryError, SecondaryLoading, NotImplemented } from "../discover/secondary-ui";

function toServiceError(error: unknown): ServiceError {
  if (error instanceof ServiceError) return error;
  return new ServiceError({
    code: "UNKNOWN",
    message: error instanceof Error ? error.message : "通知加载失败",
    actionId: "notification.list",
    requestId: "local",
  });
}

function formatTime(ms: number): string {
  if (!ms || !Number.isFinite(ms)) return "";
  const d = new Date(ms > 1e12 ? ms : ms * 1000);
  if (Number.isNaN(d.getTime())) return "";
  const now = Date.now();
  const diff = now - d.getTime();
  if (diff < 60_000) return "刚刚";
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)} 分钟前`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)} 小时前`;
  return `${d.getMonth() + 1}月${d.getDate()}日`;
}

function NotificationKindIcon({ kind }: { kind: string }) {
  if (kind.includes("like") || kind.includes("赞")) return <MomIcon name="heart" size={15} filled />;
  if (kind.includes("comment") || kind.includes("评论")) return <MomIcon name="comment" size={15} />;
  return <Icon name="bell" size={15} />;
}

export function NotificationCenter({
  open,
  onClose,
  onUnreadChange,
}: {
  open: boolean;
  onClose: () => void;
  onUnreadChange?: (unread: number) => void;
}) {
  const [items, setItems] = useState<MomentNotification[]>([]);
  const [phase, setPhase] = useState<"loading" | "success" | "error" | "notimpl">("loading");
  const [error, setError] = useState<ServiceError | null>(null);
  const [notImplMessage, setNotImplMessage] = useState<string>("");
  const [unread, setUnread] = useState(0);
  const [hasMore, setHasMore] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [marking, setMarking] = useState(false);
  const [markError, setMarkError] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const seqRef = useRef(0);
  const nextCursorRef = useRef<number | null>(null);

  const load = useCallback(
    async (reset: boolean) => {
      const seq = ++seqRef.current;
      if (reset) {
        setPhase("loading");
        setError(null);
        setMarkError(null);
      }
      try {
        const page = await listNotifications(reset ? null : nextCursorRef.current);
        if (seq !== seqRef.current) return;
        setItems((prev) => {
          if (reset) return page.items;
          const seen = new Set(prev.map((n) => n.id));
          return [...prev, ...page.items.filter((n) => !seen.has(n.id))];
        });
        setUnread(page.unreadCount);
        setHasMore(page.hasMore);
        nextCursorRef.current = page.nextCursor;
        setPhase("success");
        onUnreadChange?.(page.unreadCount);
      } catch (e) {
        if (seq !== seqRef.current) return;
        if (e instanceof ServiceError && e.code === "NOT_IMPLEMENTED") {
          // 桥/服务端明确未接入：如实占位，不渲染任何伪造通知。
          setNotImplMessage(e.message);
          setPhase("notimpl");
        } else {
          setError(toServiceError(e));
          setPhase("error");
        }
      }
    },
    [onUnreadChange],
  );

  useEffect(() => {
    if (open) {
      nextCursorRef.current = null;
      void load(true);
    }
  }, [open, reloadKey, load]);

  const loadMore = useCallback(async () => {
    if (loadingMore || !hasMore || nextCursorRef.current == null) return;
    setLoadingMore(true);
    try {
      await load(false);
    } finally {
      setLoadingMore(false);
    }
  }, [loadingMore, hasMore, load]);

  const markAllRead = useCallback(async () => {
    const latestSeq = items[0]?.seq;
    if (!latestSeq || marking) return;
    setMarking(true);
    setMarkError(null);
    try {
      await markNotificationsRead(latestSeq);
      await load(true);
    } catch (e) {
      setMarkError(e instanceof ServiceError ? e.message : e instanceof Error ? e.message : "已读操作失败");
    } finally {
      setMarking(false);
    }
  }, [items, marking, load]);

  const unreadCount = items.filter((n) => !n.read).length;

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="通知"
      width={420}
      footer={
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
          <span style={{ fontSize: 12, color: "var(--wx-text-tertiary)" }}>
            {phase === "success" && unread > 0 ? `${unread} 条未读` : ""}
          </span>
          <Btn size="sm" variant="primary" disabled={marking || unreadCount === 0 || phase !== "success"} onClick={() => void markAllRead()}>
            {marking ? "处理中…" : "全部已读"}
          </Btn>
        </div>
      }
    >
      {phase === "loading" ? (
        <SecondaryLoading text="正在加载通知…" />
      ) : phase === "notimpl" ? (
        <NotImplemented
          detail={
            notImplMessage ||
            "当前版本未接入通知中心：桥层 notification.* 动作或服务端通知收件箱未就绪，暂不展示点赞/评论通知。"
          }
        />
      ) : phase === "error" ? (
        <SecondaryError error={error} onRetry={() => setReloadKey((k) => k + 1)} />
      ) : items.length === 0 ? (
        <SecondaryEmpty text="暂无通知" />
      ) : (
        <div className="moments-notif-list" role="list" aria-label="通知列表">
          {items.map((n) => (
            <div
              key={n.id}
              role="listitem"
              className={"moments-notif" + (n.read ? "" : " is-unread")}
              data-testid="moment-notification"
            >
              <span className="moments-notif__icon">
                <NotificationKindIcon kind={n.kind} />
              </span>
              <div className="moments-notif__body">
                <div className="moments-notif__text">{n.text || "收到一条新通知"}</div>
                <div className="moments-notif__time">{formatTime(n.createdAt)}</div>
              </div>
              {!n.read && <span className="moments-notif__dot" aria-label="未读" />}
            </div>
          ))}
          {hasMore ? (
            <button
              type="button"
              className="moments-notif__more"
              disabled={loadingMore}
              onClick={() => void loadMore()}
            >
              {loadingMore ? "加载中…" : "加载更多"}
            </button>
          ) : (
            <div className="moments-notif__end">没有更多了</div>
          )}
        </div>
      )}
      {markError && (
        <div role="alert" style={{ marginTop: 8, fontSize: 12, color: "var(--wx-danger)" }}>
          {markError}
        </div>
      )}
    </Modal>
  );
}
