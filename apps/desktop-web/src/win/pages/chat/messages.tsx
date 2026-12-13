import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { Avatar, Btn, EmptyState, Menu, useToast } from "../../ui";
import { Icon } from "../../icons";
import type { Msg } from "../../data";
import { isDemoMode } from "../../demo";
import { go } from "../../router";
import { isMac } from "../../platform";
import {
  useConversation,
  useDesktopAppService,
  useMessage,
  type ChatMessage,
} from "../../service";
import { useChatConvId } from "./use-chat-route";
import { describeError, fetchMediaBlob } from "./media-api";
import { VoiceMessageBubble } from "./voice-bubble";
import { ForwardPickerModal } from "./forward-picker";
import { EmojiText } from "./EmojiText";
import { sanitizeEmojiTokens } from "./emoji-token";

/* ========================================================================== */
/* 演示态：逐字保留 Wave 1 基线 DOM/class（13 张聊天/群聊/预览基线像素对照）。  */
/* 仅在 isDemoMode() 为真时渲染；真实态走下方 RealMessageList。                 */
/* ========================================================================== */

/** Message stream: other / self (green bubble) / centered system gray text. */
function DemoMessageList({ msgs, isGroup }: { msgs: Msg[]; isGroup: boolean }) {
  return (
    <div className="wx-chat__scroll">
      {msgs.map((m) =>
        m.system ? (
          <div key={m.id} className="wx-msg__sys">
            {sanitizeEmojiTokens(m.text ?? "")}
          </div>
        ) : (
          <div
            key={m.id}
            className={
              "wx-msg" +
              (m.self ? " wx-msg--self" : "") +
              (isGroup && !m.self ? " wx-c2-msg--other" : "")
            }
          >
            <Avatar name={m.who ?? "?"} size={36} radius={4} />
            <div className="wx-c2-msg__body">
              {isGroup && !m.self && <div className="wx-msg__name">{m.who}</div>}
              <div className="wx-msg__bubble">
                {m.text === "__IMG__" ? (
                  <span className="wx-c2-imgph" role="img" aria-label="图片消息占位" />
                ) : (
                  <EmojiText text={m.text ?? ""} />
                )}
              </div>
            </div>
          </div>
        ),
      )}
    </div>
  );
}

/* ========================================================================== */
/* 真实态：纯 DesktopAppService 快照驱动（message 域）。                      */
/* 乐观更新由 service 负责（PENDING→SENT/FAILED），本组件只反映快照，          */
/* 绝不在 catch 里把消息标成成功。                                              */
/* ========================================================================== */

function formatSize(size?: number): string {
  if (!size || size <= 0) return "";
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${(size / (1024 * 1024)).toFixed(1)} MB`;
}

/**
 * 服务端 outbox 排队消息（LOCAL_QUEUED）：service 把非 SERVER_ACCEPTED 的发送结果
 * 落为 PENDING，但 msg_id 已是服务端 id（非 `local-` 前缀）。这类消息走
 * `messaging.retry`（service.message.retryServer）重新入队；本地失败（FAILED）
 * 仍走 retrySend 复用原 client_msg_id + 幂等键，两条路径不混用。
 */
function isServerQueued(m: ChatMessage): boolean {
  return m.state === "PENDING" && Boolean(m.msg_id) && !m.msg_id.startsWith("local-");
}

/** 图片消息：经 media.blob.get 取真实附件字节；失败显式报错，不放假图。 */
function MediaImage({ mediaId, alt, convId }: { mediaId: string; alt: string; convId: string }) {
  const [url, setUrl] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let revoked = false;
    let objectUrl: string | null = null;
    setUrl(null);
    setError(null);
    fetchMediaBlob(mediaId)
      .then((blob) => {
        if (revoked) {
          URL.revokeObjectURL(blob.url);
          return;
        }
        objectUrl = blob.url;
        setUrl(blob.url);
      })
      .catch((e) => setError(describeError(e)));
    return () => {
      revoked = true;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [mediaId]);

  if (error) {
    return (
      <span className="wx-c2-media-fail" role="img" aria-label="图片加载失败">
        图片加载失败
      </span>
    );
  }
  if (!url) {
    return <span className="wx-c2-media-loading" role="img" aria-label="图片加载中" />;
  }
  return (
    <img
      className="wx-c2-media-img"
      src={url}
      alt={alt}
      onClick={() => go(`/chats/${convId}`, { preview: "1", media: mediaId, name: alt })}
    />
  );
}

/** 文件消息：名称/大小 + 点击经 media.blob.get 下载。 */
function FileChip({ msg }: { msg: ChatMessage }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const mediaId = msg.body.media_id;
  const name = msg.body.name || "文件";
  const size = formatSize(msg.body.size);

  const open = async () => {
    if (!mediaId || busy) return;
    setBusy(true);
    try {
      const blob = await fetchMediaBlob(mediaId);
      const a = document.createElement("a");
      a.href = blob.url;
      a.download = name;
      document.body.appendChild(a);
      a.click();
      a.remove();
      window.setTimeout(() => URL.revokeObjectURL(blob.url), 4000);
    } catch (e) {
      toast(`文件打开失败：${describeError(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <button type="button" className="wx-c2-file-chip" onClick={() => void open()} disabled={busy}>
      <Icon name="file" size={16} />
      <span className="wx-c2-file-chip__name" title={name}>
        {name}
      </span>
      {size && <span className="wx-c2-file-chip__size">{size}</span>}
    </button>
  );
}

/**
 * 已读上报：可见且窗口聚焦时 markRead，节流 1s；失败静默重试一次后放弃。
 * 已读非关键路径，不弹错；绝不本地伪造对方已读（只调 service）。
 */
function useMarkRead(convId: string | undefined) {
  const svc = useDesktopAppService();
  const lastCallAt = useRef(0);

  useEffect(() => {
    if (!convId) return;
    let cancelled = false;
    let retryTimer: number | undefined;

    const doRead = async () => {
      const now = Date.now();
      if (now - lastCallAt.current < 1000) return; // 节流 1s，避免刷屏
      lastCallAt.current = now;
      try {
        await svc.message.markRead(convId);
      } catch {
        if (cancelled) return;
        // 静默重试一次；仍失败则放弃（已读非关键路径，不弹错）。
        retryTimer = window.setTimeout(() => {
          svc.message.markRead(convId).catch(() => undefined);
        }, 1200);
      }
    };

    const onVisibility = () => {
      if (document.visibilityState === "visible") void doRead();
    };
    const onFocus = () => void doRead();

    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("focus", onFocus);
    void doRead();

    return () => {
      cancelled = true;
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("focus", onFocus);
      if (retryTimer) window.clearTimeout(retryTimer);
    };
  }, [convId, svc]);
}

/** 未选会话 / 该会话尚无消息时的稳定空数组：避免每次渲染新建 [] 让依赖 messages 的 effect 抖动。 */
const EMPTY_MESSAGES: ChatMessage[] = [];

function RealMessageList({ isGroup: propIsGroup }: { isGroup: boolean }) {
  const convId = useChatConvId();
  const svc = useDesktopAppService();
  const msgState = useMessage();
  const convState = useConversation();
  const toast = useToast();

  const scrollRef = useRef<HTMLDivElement>(null);
  const anchorScrollHeight = useRef<number | null>(null);
  const atBottomRef = useRef(true);
  const prevLenRef = useRef(0);
  const didInitScrollRef = useRef<string | null>(null);
  const [newCount, setNewCount] = useState(0);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [olderError, setOlderError] = useState<string | null>(null);
  const [retryingId, setRetryingId] = useState<string | null>(null);
  const [retryingServerId, setRetryingServerId] = useState<string | null>(null);
  const [forwardMenu, setForwardMenu] = useState<{ x: number; y: number; msgId: string } | null>(null);
  const [forwardTarget, setForwardTarget] = useState<{ convId: string; msgId: string } | null>(null);

  useMarkRead(convId);

  // macOS 原生右键菜单（win/macos/context-menu.tsx）点“转发”后广播此事件；
  // 由本组件打开同一个转发选择器，避免在 context-menu.tsx 里直接依赖 React 树。
  useEffect(() => {
    const onForwardRequest = (e: Event) => {
      const detail = (e as CustomEvent<{ convId?: string; msgId?: string }>).detail;
      if (!detail?.msgId) return;
      if (convId && detail.convId && detail.convId !== convId) return;
      setForwardTarget({ convId: convId ?? detail.convId ?? "", msgId: detail.msgId });
    };
    window.addEventListener("wx:forward-message", onForwardRequest);
    return () => window.removeEventListener("wx:forward-message", onForwardRequest);
  }, [convId]);

  // 条件表达式（?? [] 与三元 else 分支）每次渲染都会产生新数组引用，会让下方依赖
  // messages 的 useEffect/useLayoutEffect 每次渲染都重跑；用 useMemo 固定引用，
  // 缺失时回退到模块级稳定空数组，只有 convId 或 byConv 快照变化才重新派生。
  const messages = useMemo(
    () => (convId ? msgState.byConv[convId] ?? EMPTY_MESSAGES : EMPTY_MESSAGES),
    [convId, msgState.byConv],
  );
  const hasMore = convId ? Boolean(msgState.hasMore[convId]) : false;
  const nextCursor = convId ? msgState.nextCursor[convId] ?? null : null;
  const conv = convId ? convState.items.find((c) => c.conv_id === convId) : undefined;
  const isGroupChat = propIsGroup || conv?.kind === "group";

  /* 进入/切换会话：选中 + 首屏分页。 */
  useEffect(() => {
    if (!convId) return;
    svc.message.select(convId);
    void svc.message.page(convId).catch(() => {
      /* 错误已写入 msgState.error，由内联错误态展示，不静默吞掉。 */
    });
  }, [convId, svc]);

  /* 切换会话重置本地滚动/分页 UI 态。 */
  useEffect(() => {
    setNewCount(0);
    setOlderError(null);
    setLoadingOlder(false);
    atBottomRef.current = true;
    prevLenRef.current = 0;
    didInitScrollRef.current = null;
  }, [convId]);

  /* 首屏消息到达后滚到底。 */
  useEffect(() => {
    const el = scrollRef.current;
    if (!el || !convId) return;
    if (didInitScrollRef.current !== convId && messages.length > 0) {
      didInitScrollRef.current = convId;
      el.scrollTop = el.scrollHeight;
    }
  }, [convId, messages.length]);

  /* 新消息到达：仅当用户本来在底部才自动滚底，否则累计“N 条新消息”。 */
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const len = messages.length;
    if (len > prevLenRef.current) {
      const added = len - prevLenRef.current;
      if (atBottomRef.current) {
        el.scrollTop = el.scrollHeight;
      } else {
        setNewCount((c) => c + added);
      }
    }
    prevLenRef.current = len;
  }, [messages]);

  /* 上一页加载后恢复滚动锚点，避免跳动。 */
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (el && anchorScrollHeight.current != null) {
      el.scrollTop = el.scrollHeight - anchorScrollHeight.current;
      anchorScrollHeight.current = null;
    }
  }, [messages]);

  const loadOlder = useCallback(async () => {
    const el = scrollRef.current;
    if (!convId || !el || loadingOlder || !hasMore) return;
    anchorScrollHeight.current = el.scrollHeight;
    setLoadingOlder(true);
    setOlderError(null);
    try {
      await svc.message.page(convId, nextCursor ?? undefined);
    } catch (e) {
      anchorScrollHeight.current = null;
      setOlderError(describeError(e));
    } finally {
      setLoadingOlder(false);
    }
  }, [convId, loadingOlder, hasMore, nextCursor, svc]);

  const onScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
    atBottomRef.current = nearBottom;
    if (nearBottom) setNewCount(0);
    if (el.scrollTop < 40) void loadOlder();
  }, [loadOlder]);

  const jumpToBottom = useCallback(() => {
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
    atBottomRef.current = true;
    setNewCount(0);
  }, []);

  const retrySend = useCallback(
    async (m: ChatMessage) => {
      if (!convId || !m.client_msg_id || retryingId) return;
      setRetryingId(m.client_msg_id);
      try {
        // service 复用原 client_msg_id 与幂等键，不重复 append。
        await svc.message.retrySend(convId, m.client_msg_id);
      } catch (e) {
        toast(`重试失败：${describeError(e)}`);
      } finally {
        setRetryingId(null);
      }
    },
    [convId, retryingId, svc, toast],
  );

  /** 服务端 outbox 排队消息（LOCAL_QUEUED）重发：走 messaging.retry，按 msg_id 重新入队。 */
  const retryServer = useCallback(
    async (m: ChatMessage) => {
      if (!convId || !m.msg_id || retryingServerId) return;
      setRetryingServerId(m.msg_id);
      try {
        await svc.message.retryServer(m.msg_id);
        toast("已重新加入发送队列");
      } catch (e) {
        toast(`重发失败：${describeError(e)}`);
      } finally {
        setRetryingServerId(null);
      }
    },
    [convId, retryingServerId, svc, toast],
  );

  /** Windows/Web 消息气泡右键菜单；macOS 由原生委托接管（见 context-menu.tsx）。 */
  const openForwardMenu = useCallback(
    (e: React.MouseEvent, m: ChatMessage) => {
      if (isMac) return;
      e.preventDefault();
      const msgId = m.msg_id || m.client_msg_id || "";
      if (!msgId) return;
      setForwardMenu({ x: e.clientX, y: e.clientY, msgId });
    },
    [],
  );

  const recall = useCallback(
    async (m: ChatMessage) => {
      if (!convId) return;
      try {
        // 成功后 service 把快照置为 RECALLED；CONFLICT/FORBIDDEN 抛错且不改本地态。
        await svc.message.recall(convId, m.msg_id);
      } catch (e) {
        toast(`撤回失败：${describeError(e)}`);
      }
    },
    [convId, svc, toast],
  );

  if (!convId) return null;

  const initialLoading = msgState.loading && messages.length === 0;
  const initialError = msgState.error && messages.length === 0;

  return (
    <div className="wx-c2-scroll-wrap">
      <div className="wx-chat__scroll" ref={scrollRef} onScroll={onScroll}>
        {messages.length > 0 && (
          <div className="wx-c2-scroll-top">
            {loadingOlder && <span className="wx-c2-scroll-top__hint">加载中…</span>}
            {olderError && (
              <span className="wx-c2-inline-error">
                历史消息加载失败：{olderError}
                <button type="button" className="wx-c2-inline-error__retry" onClick={() => void loadOlder()}>
                  重试
                </button>
              </span>
            )}
            {!loadingOlder && !olderError && !hasMore && (
              <span className="wx-c2-scroll-top__hint">没有更多消息</span>
            )}
          </div>
        )}

        {initialLoading && (
          <div className="wx-c2-skeleton" aria-label="消息加载中">
            {[0, 1, 2, 3].map((i) => (
              <div key={i} className="wx-c2-skeleton__row">
                <span className="wx-c2-skeleton__avatar" />
                <span className="wx-c2-skeleton__line" />
              </div>
            ))}
          </div>
        )}

        {initialError && (
          <div className="wx-c2-inline-error wx-c2-inline-error--block" role="alert">
            <span>消息加载失败：{describeError(msgState.error)}</span>
            <Btn size="sm" onClick={() => void svc.message.page(convId)}>
              重试
            </Btn>
          </div>
        )}

        {!initialLoading && !initialError && messages.length === 0 && (
          <EmptyState icon="chat" text="暂无消息，发送第一条消息吧" />
        )}

        {messages.map((m) => {
          if (m.state === "RECALLED") {
            return (
              <div key={m.msg_id || m.client_msg_id} className="wx-msg__sys">
                {m.direction === "out" ? "你撤回了一条消息" : `${m.sender.name || "对方"}撤回了一条消息`}
              </div>
            );
          }

          const self = m.direction === "out";
          const key = m.msg_id || m.client_msg_id || `${m.conv_id}-${m.seq ?? ""}`;
          return (
            <div
              key={key}
              className={
                "wx-msg" +
                (self ? " wx-msg--self" : "") +
                (isGroupChat && !self ? " wx-c2-msg--other" : "")
              }
            >
              <Avatar name={m.sender.name || "?"} size={36} radius={4} />
              <div className="wx-c2-msg__body">
                {isGroupChat && !self && <div className="wx-msg__name">{m.sender.name}</div>}
                <div
                  className="wx-msg__bubble"
                  data-msg-id={m.msg_id || m.client_msg_id || ""}
                  data-conv-id={convId}
                  data-direction={m.direction}
                  data-state={m.state}
                  onContextMenu={(e) => openForwardMenu(e, m)}
                >
                  {m.body.kind === "image" && m.body.media_id ? (
                    <MediaImage mediaId={m.body.media_id} alt={m.body.name || "图片"} convId={convId} />
                  ) : m.body.kind === "voice" && m.body.media_id ? (
                    <VoiceMessageBubble msg={m} />
                  ) : m.body.kind === "file" && m.body.media_id ? (
                    <FileChip msg={m} />
                  ) : (
                    <span className="wx-c2-msg__text">
                      <EmojiText text={m.body.text ?? ""} />
                    </span>
                  )}
                </div>

                <div className="wx-c2-msg__meta">
                  {self && m.state === "PENDING" && !isServerQueued(m) && (
                    <span className="wx-c2-msg__status wx-c2-msg__status--pending">发送中…</span>
                  )}
                  {self && m.state === "PENDING" && isServerQueued(m) && (
                    <button
                      type="button"
                      className="wx-c2-msg__retry"
                      aria-label="重发消息"
                      title="重新加入发送队列（messaging.retry）"
                      disabled={retryingServerId === m.msg_id}
                      onClick={() => void retryServer(m)}
                    >
                      {retryingServerId === m.msg_id ? "重发中…" : "重发"}
                    </button>
                  )}
                  {self && m.state === "FAILED" && (
                    <>
                      <span className="wx-c2-msg__status wx-c2-msg__status--failed">发送失败</span>
                      <button
                        type="button"
                        className="wx-c2-msg__retry"
                        aria-label="重试发送"
                        disabled={retryingId === m.client_msg_id}
                        onClick={() => void retrySend(m)}
                      >
                        {retryingId === m.client_msg_id ? "重试中…" : "重试"}
                      </button>
                    </>
                  )}
                  {self && m.state === "SENT" && (
                    <button
                      type="button"
                      className="wx-c2-msg__recall"
                      aria-label="撤回消息"
                      title="撤回"
                      onClick={() => void recall(m)}
                    >
                      撤回
                    </button>
                  )}
                  <button
                    type="button"
                    className="wx-c2-msg__recall"
                    aria-label="转发消息"
                    title="转发到其他会话"
                    onClick={() =>
                      setForwardTarget({ convId: convId ?? "", msgId: m.msg_id || m.client_msg_id || "" })
                    }
                  >
                    转发
                  </button>
                </div>
              </div>
            </div>
          );
        })}
      </div>

      {newCount > 0 && (
        <button type="button" className="wx-c2-newmsg-pill" onClick={jumpToBottom}>
          {newCount} 条新消息
        </button>
      )}

      <Menu
        open={forwardMenu !== null}
        x={forwardMenu?.x}
        y={forwardMenu?.y}
        onClose={() => setForwardMenu(null)}
        items={[
          {
            label: "转发",
            icon: "send",
            onClick: () => {
              if (forwardMenu) {
                setForwardTarget({ convId: convId ?? "", msgId: forwardMenu.msgId });
              }
            },
          },
        ]}
      />
      <ForwardPickerModal
        open={forwardTarget !== null}
        onClose={() => setForwardTarget(null)}
        fromConvId={forwardTarget?.convId ?? ""}
        msgIds={forwardTarget ? [forwardTarget.msgId] : []}
      />
    </div>
  );
}

/** Message stream: other / self (green bubble) / centered system gray text.
 *  `msgs` 仅演示态使用（chat.tsx 传入 fixture）；真实态由 service 快照驱动，可省略。 */
export function MessageList({ msgs, isGroup }: { msgs?: Msg[]; isGroup: boolean }) {
  if (isDemoMode()) {
    return <DemoMessageList msgs={msgs ?? []} isGroup={isGroup} />;
  }
  return <RealMessageList isGroup={isGroup} />;
}

/** Faint double-bubble watermark for the wide empty chat state (reference 05). */
export function Watermark() {
  return (
    <div className="wx-c2-watermark" aria-hidden="true">
      <svg width="150" height="120" viewBox="0 0 150 120" fill="none">
        <path
          d="M58 14C33.7 14 14 31.3 14 52.6c0 11.6 6.3 22 16.2 29.1L25 96l15.6-7.9c5.5 1.5 11.4 2.3 17.4 2.3 24.3 0 44-17.3 44-38.7S82.3 14 58 14Z"
          fill="currentColor"
        />
        <circle cx="44" cy="47" r="5" style={{ fill: "var(--wx-bg-content)" }} />
        <circle cx="72" cy="47" r="5" style={{ fill: "var(--wx-bg-content)" }} />
        <path
          d="M136 74.5c0-18.6-18-33.7-40.2-33.7S55.6 55.9 55.6 74.5 73.6 108 95.8 108c5 0 9.8-.7 14.2-2l13.4 6.8-4.6-12.6c10.3-6.3 17.2-15.8 17.2-25.7Z"
          fill="currentColor"
        />
        <circle cx="82" cy="71" r="4.2" style={{ fill: "var(--wx-bg-content)" }} />
        <circle cx="108" cy="71" r="4.2" style={{ fill: "var(--wx-bg-content)" }} />
      </svg>
    </div>
  );
}
