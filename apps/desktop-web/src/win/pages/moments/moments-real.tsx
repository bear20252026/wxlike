/**
 * 朋友圈（动态）真实链路（Wave 1 二级页 D 路 / R42-A4 补完）。
 *
 * 仅在 isDemoMode() === false 挂载；演示态由 moments-view.tsx 原 fixture 分支渲染。
 * - moment.feed 真实投影 + 首屏/分页 cursor + 加载/空/错误态，到底显示「没有更多了」；
 * - 发动态：选图 → media.upload 三步分片 → moment.publish 带 media_ids，
 *   上传/发布失败明确报错，绝不乐观插入假动态；
 * - moment.like|unlike / moment.comment 真实写，乐观更新失败回滚并提示；
 * - 通知中心接 notification.list/read（G05 动作面）；桥未接入时由通知组件如实占位。
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { Icon } from "../../icons";
import { Avatar, Btn, useToast } from "../../ui";
import { useAuth, ServiceError } from "../../service";
import { MomIcon } from "./moments-icons";
import {
  commentMoment,
  likeMoment,
  listMomentsPage,
  publishMoment,
  resolveMomentImageUrl,
  unlikeMoment,
  uploadMomentImage,
  type MomentPost,
} from "./moments-api";
import { NotificationCenter } from "./moments-notifications";
import { InlineError, SecondaryEmpty, SecondaryError, SecondaryLoading } from "../discover/secondary-ui";
import "./moments.css";

function toServiceError(error: unknown): ServiceError {
  if (error instanceof ServiceError) return error;
  return new ServiceError({
    code: "UNKNOWN",
    message: error instanceof Error ? error.message : "动态操作失败",
    actionId: "moment",
    requestId: "local",
  });
}

const MAX_IMAGES = 9;
const MAX_IMAGE_BYTES = 20 * 1024 * 1024;

interface PickedImage {
  localId: string;
  file: File;
  previewUrl: string;
}

function useMoments() {
  const [posts, setPosts] = useState<MomentPost[]>([]);
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [moreError, setMoreError] = useState<ServiceError | null>(null);
  const [error, setError] = useState<ServiceError | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const [hasMore, setHasMore] = useState(false);
  const cursorRef = useRef<number | null>(null);
  const loadingMoreRef = useRef(false);
  const loadSeqRef = useRef(0);

  const load = useCallback(async () => {
    const seq = ++loadSeqRef.current;
    setLoading(true);
    setError(null);
    try {
      const page = await listMomentsPage(null);
      if (seq !== loadSeqRef.current) return;
      setPosts(page.posts);
      setHasMore(page.hasMore);
      cursorRef.current = page.nextCursor;
    } catch (e) {
      if (seq === loadSeqRef.current) setError(toServiceError(e));
    } finally {
      if (seq === loadSeqRef.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, reloadKey]);

  const reload = useCallback(() => setReloadKey((k) => k + 1), []);

  const loadMore = useCallback(async () => {
    if (loadingMoreRef.current || !hasMore || cursorRef.current == null) return;
    loadingMoreRef.current = true;
    setLoadingMore(true);
    setMoreError(null);
    const cursor = cursorRef.current;
    try {
      const page = await listMomentsPage(cursor);
      setPosts((prev) => {
        const seen = new Set(prev.map((p) => p.id));
        return [...prev, ...page.posts.filter((p) => !seen.has(p.id))];
      });
      setHasMore(page.hasMore);
      cursorRef.current = page.nextCursor;
    } catch (e) {
      setMoreError(toServiceError(e));
    } finally {
      loadingMoreRef.current = false;
      setLoadingMore(false);
    }
  }, [hasMore]);

  /** 发布：先逐张上传拿 media_id，再带 media_ids 发布；任一失败即抛错，不插假帖。 */
  const publish = useCallback(
    async (text: string, files: File[]) => {
      const mediaIds: string[] = [];
      for (const file of files) {
        // 上传失败直接抛出，由封面捕获并展示；不会走到 moment.publish。
        const mediaId = await uploadMomentImage(file);
        mediaIds.push(mediaId);
      }
      await publishMoment(text, mediaIds);
      // 成功后重新拉首屏，以服务端返回为准，不做本地乐观插入。
      await load();
    },
    [load],
  );

  /** 点赞/取消：乐观翻转，失败回滚并抛错。 */
  const toggleLike = useCallback(
    async (post: MomentPost) => {
      const prev = posts;
      const willLike = !post.liked;
      setPosts((cur) =>
        cur.map((p) =>
          p.id === post.id
            ? {
                ...p,
                liked: willLike,
                likes: willLike ? [...p.likes.filter((n) => n !== "我"), "我"] : p.likes.filter((n) => n !== "我"),
              }
            : p,
        ),
      );
      try {
        if (willLike) await likeMoment(post.id);
        else await unlikeMoment(post.id);
      } catch (e) {
        setPosts(prev);
        throw toServiceError(e);
      }
    },
    [posts],
  );

  /** 评论：乐观追加，失败回滚并抛错。 */
  const sendComment = useCallback(
    async (postId: string, text: string) => {
      const prev = posts;
      setPosts((cur) =>
        cur.map((p) => (p.id === postId ? { ...p, comments: [...p.comments, { who: "我", text }] } : p)),
      );
      try {
        await commentMoment(postId, text);
      } catch (e) {
        setPosts(prev);
        throw toServiceError(e);
      }
    },
    [posts],
  );

  return {
    posts,
    loading,
    loadingMore,
    moreError,
    error,
    hasMore,
    loadMore,
    reload,
    publish,
    toggleLike,
    sendComment,
  };
}

/* ---------------- 封面 ---------------- */
function MomentsCoverReal({
  meName,
  onRefresh,
  onPublish,
  publishing,
  unread,
  onOpenNotifications,
}: {
  meName: string;
  onRefresh: () => void;
  onPublish: (text: string, files: File[]) => Promise<void>;
  publishing: boolean;
  unread: number;
  onOpenNotifications: () => void;
}) {
  const [composing, setComposing] = useState(false);
  const [text, setText] = useState("");
  const [picked, setPicked] = useState<PickedImage[]>([]);
  const [publishError, setPublishError] = useState<ServiceError | null>(null);
  const [pickError, setPickError] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    return () => {
      picked.forEach((p) => URL.revokeObjectURL(p.previewUrl));
    };
    // 仅在卸载时释放预览 URL；picked 变化由 remove/提交成功自行释放。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const openPicker = () => fileInputRef.current?.click();

  const onPickFiles = (event: React.ChangeEvent<HTMLInputElement>) => {
    setPickError(null);
    const incoming = Array.from(event.target.files ?? []);
    event.target.value = "";
    if (incoming.length === 0) return;
    const accepted: PickedImage[] = [];
    for (const file of incoming) {
      if (!file.type.startsWith("image/")) {
        setPickError(`「${file.name}」不是图片，已跳过`);
        continue;
      }
      if (file.size > MAX_IMAGE_BYTES) {
        setPickError(`「${file.name}」超过 20MB，已跳过`);
        continue;
      }
      accepted.push({ localId: `${Date.now()}-${Math.random().toString(36).slice(2)}`, file, previewUrl: URL.createObjectURL(file) });
    }
    setPicked((prev) => {
      const room = MAX_IMAGES - prev.length;
      if (room <= 0) {
        setPickError(`最多 ${MAX_IMAGES} 张图片`);
        return prev;
      }
      const next = [...prev, ...accepted.slice(0, room)];
      if (accepted.length > room) setPickError(`最多 ${MAX_IMAGES} 张图片，已保留前 ${room} 张`);
      return next;
    });
  };

  const removeImage = (localId: string) => {
    setPicked((prev) => {
      const target = prev.find((p) => p.localId === localId);
      if (target) URL.revokeObjectURL(target.previewUrl);
      return prev.filter((p) => p.localId !== localId);
    });
  };

  const closeComposer = () => {
    picked.forEach((p) => URL.revokeObjectURL(p.previewUrl));
    setPicked([]);
    setText("");
    setPublishError(null);
    setPickError(null);
    setComposing(false);
  };

  const submit = async () => {
    const value = text.trim();
    if (!value && picked.length === 0) return;
    setPublishError(null);
    try {
      await onPublish(value, picked.map((p) => p.file));
      picked.forEach((p) => URL.revokeObjectURL(p.previewUrl));
      setPicked([]);
      setText("");
      setComposing(false);
    } catch (e) {
      // 上传或发布失败：保留已选图片与文案，明确报错，不做乐观插入。
      setPublishError(toServiceError(e));
    }
  };

  const canSubmit = (!text.trim() && picked.length === 0) || publishing;

  return (
    <div className="moments__cover">
      <svg
        className="moments__cover-art"
        viewBox="0 0 1200 288"
        preserveAspectRatio="xMidYMid slice"
        style={{ color: "var(--wx-text-on-brand)" }}
        aria-hidden="true"
      >
        <circle cx="980" cy="66" r="44" fill="currentColor" opacity="0.18" />
        <path d="M0 208 C180 158 320 232 520 190 C720 150 860 222 1200 168 L1200 288 L0 288 Z" fill="currentColor" opacity="0.16" />
        <path d="M0 240 C220 200 420 262 640 224 C860 188 1020 252 1200 218 L1200 288 L0 288 Z" fill="currentColor" opacity="0.22" />
      </svg>
      <div className="moments__cover-actions">
        <button type="button" className="moments__cover-btn" aria-label="刷新动态" title="刷新" onClick={onRefresh}>
          <MomIcon name="refresh" size={18} />
        </button>
        <button
          type="button"
          className="moments__cover-btn"
          aria-label="通知"
          title="通知中心"
          onClick={onOpenNotifications}
          style={{ position: "relative" }}
        >
          <Icon name="bell" size={18} />
          {unread > 0 && (
            <span className="moments__bell-badge" data-testid="moments-unread-badge">
              {unread > 99 ? "99+" : unread}
            </span>
          )}
        </button>
        <button
          type="button"
          className="moments__cover-btn"
          aria-label="发布动态"
          title="发布动态"
          onClick={() => setComposing((v) => !v)}
        >
          <MomIcon name="camera" size={18} />
        </button>
      </div>
      <div className="moments__cover-me">
        <span className="moments__cover-name">{meName}</span>
        <span className="moments__cover-avatar">
          <Avatar name={meName} size={48} radius={6} />
        </span>
      </div>
      {composing && (
        <div
          style={{
            position: "absolute",
            right: 16,
            top: 56,
            width: 340,
            maxWidth: "calc(100% - 32px)",
            background: "var(--wx-bg-card)",
            border: "1px solid var(--wx-border-divider)",
            borderRadius: 10,
            boxShadow: "var(--wx-shadow-modal)",
            padding: 12,
            zIndex: 5,
          }}
        >
          <textarea
            className="wx-input"
            rows={4}
            placeholder="发表动态…（可只发图片）"
            value={text}
            onChange={(e) => setText(e.target.value)}
            aria-label="动态内容"
            style={{ resize: "vertical" }}
          />
          <input
            ref={fileInputRef}
            type="file"
            accept="image/*"
            multiple
            hidden
            data-testid="moment-image-input"
            onChange={onPickFiles}
          />
          <div className="moments__composer-toolbar">
            <button type="button" className="moments__pick-btn" onClick={openPicker} disabled={publishing || picked.length >= MAX_IMAGES}>
              <Icon name="image" size={15} />
              选图（{picked.length}/{MAX_IMAGES}）
            </button>
            {pickError && <span className="moments__pick-error" role="alert">{pickError}</span>}
          </div>
          {picked.length > 0 && (
            <div className="moments__picked">
              {picked.map((p) => (
                <div key={p.localId} className="moments__picked-item">
                  <img src={p.previewUrl} alt={p.file.name} />
                  <button
                    type="button"
                    className="moments__picked-remove"
                    aria-label={`移除图片 ${p.file.name}`}
                    onClick={() => removeImage(p.localId)}
                    disabled={publishing}
                  >
                    <Icon name="close" size={12} />
                  </button>
                </div>
              ))}
            </div>
          )}
          {publishError && <InlineError error={publishError} />}
          <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 8 }}>
            <Btn size="sm" onClick={closeComposer} disabled={publishing}>
              取消
            </Btn>
            <Btn size="sm" variant="primary" disabled={canSubmit} onClick={() => void submit()}>
              {publishing ? "发布中…" : "发布"}
            </Btn>
          </div>
        </div>
      )}
    </div>
  );
}

/* ---------------- 单条动态图片（签名 URL，失败回退占位） ---------------- */
function MomentImage({ mediaId }: { mediaId: string }) {
  const [url, setUrl] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let alive = true;
    resolveMomentImageUrl(mediaId)
      .then((u) => {
        if (!alive) return;
        if (u) setUrl(u);
        else setFailed(true);
      })
      .catch(() => {
        if (alive) setFailed(true);
      });
    return () => {
      alive = false;
    };
  }, [mediaId]);

  if (url && !failed) {
    return <img className="moment__img-photo" src={url} alt="动态图片" onError={() => setFailed(true)} />;
  }
  return (
    <div className="moment__img">
      <Icon name="image" size={28} />
    </div>
  );
}

/* ---------------- 单条动态（真实态） ---------------- */
function RealPostCard({
  post,
  onToggleLike,
  onComment,
}: {
  post: MomentPost;
  onToggleLike: (post: MomentPost) => Promise<void>;
  onComment: (postId: string, text: string) => Promise<void>;
}) {
  const toast = useToast();
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);

  const toggleLike = async () => {
    setBusy(true);
    try {
      await onToggleLike(post);
    } catch (e) {
      toast(`操作失败：${e instanceof ServiceError ? e.message : "请稍后重试"}`);
    } finally {
      setBusy(false);
    }
  };

  const sendComment = async () => {
    const text = draft.trim();
    if (!text) return;
    setBusy(true);
    try {
      await onComment(post.id, text);
      setDraft("");
      setOpen(true);
    } catch (e) {
      toast(`评论失败：${e instanceof ServiceError ? e.message : "请稍后重试"}`);
    } finally {
      setBusy(false);
    }
  };

  const showPanel = open || post.liked;

  return (
    <article className="moment">
      <Avatar name={post.avatarName} size={40} radius={4} />
      <div className="moment__body">
        <div className="moment__name">{post.author}</div>
        <p className="moment__text">{post.text}</p>

        {post.mediaIds.length > 0 ? (
          <div className="moment__imgs">
            {post.mediaIds.slice(0, 9).map((mid) => (
              <MomentImage key={mid} mediaId={mid} />
            ))}
          </div>
        ) : post.imageCount > 0 ? (
          <div className="moment__imgs">
            {Array.from({ length: Math.min(post.imageCount, 9) }).map((_, i) => (
              <div key={i} className="moment__img">
                <Icon name="image" size={28} />
              </div>
            ))}
          </div>
        ) : null}

        <div className="moment__meta">
          <span className="moment__time">{post.time}</span>
          <span className="moment__spacer" />
          <button
            type="button"
            className="moment__more"
            aria-label="点赞与评论"
            aria-expanded={open}
            onClick={() => setOpen((v) => !v)}
          >
            <Icon name="more" size={16} />
          </button>
        </div>

        {open && (
          <div className="moment__actions">
            <button
              type="button"
              className={"moment__act" + (post.liked ? " is-liked" : "")}
              disabled={busy}
              onClick={() => void toggleLike()}
            >
              <MomIcon name="heart" size={14} filled={post.liked} />
              {post.liked ? "已赞" : "赞"}
            </button>
            <button type="button" className="moment__act" onClick={() => setOpen(true)}>
              <MomIcon name="comment" size={14} />
              评论
            </button>
          </div>
        )}

        {showPanel && (
          <div className="moment__panel">
            {post.likes.length > 0 && (
              <div className="moment__likes">
                <MomIcon name="heart" size={13} filled />
                <span>{post.likes.join("、")}</span>
              </div>
            )}
            {post.comments.length > 0 && (
              <div className="moment__comments">
                {post.comments.map((c, i) => (
                  <div key={i} className="moment__comment">
                    <b>{c.who}</b>
                    {c.text}
                  </div>
                ))}
              </div>
            )}
            <div className="moment__comment-input">
              <input
                className="wx-input"
                placeholder="发表评论…"
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void sendComment();
                  }
                }}
                aria-label="评论输入"
              />
              <Btn size="sm" variant="primary" disabled={!draft.trim() || busy} onClick={() => void sendComment()}>
                发送
              </Btn>
            </div>
          </div>
        )}

        {!open && post.comments.length > 0 && (
          <button type="button" className="moment__more-comments" onClick={() => setOpen(true)}>
            余下{post.comments.length}条
            <Icon name="chevronRight" size={13} />
          </button>
        )}

        {!open && post.comments.length === 0 && post.likes.length > 0 && (
          <button type="button" className="moment__more-comments" onClick={() => setOpen(true)}>
            <MomIcon name="heart" size={13} />
            {post.likes.length} 人赞过
          </button>
        )}
      </div>
    </article>
  );
}

/* ---------------- 页面出口（真实态） ---------------- */
export function MomentsReal() {
  const auth = useAuth();
  const {
    posts,
    loading,
    loadingMore,
    moreError,
    error,
    hasMore,
    loadMore,
    reload,
    publish,
    toggleLike,
    sendComment,
  } = useMoments();
  const [publishing, setPublishing] = useState(false);
  const [notifOpen, setNotifOpen] = useState(false);
  const [unread, setUnread] = useState(0);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const meName = auth.account?.name ?? "我";

  const onPublish = async (text: string, files: File[]) => {
    setPublishing(true);
    try {
      await publish(text, files);
    } finally {
      setPublishing(false);
    }
  };

  const onScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    if (el.scrollTop + el.clientHeight >= el.scrollHeight - 160) {
      void loadMore();
    }
  }, [loadMore]);

  return (
    <div className="wx-content moments">
      <div className="moments__scroll" ref={scrollRef} onScroll={onScroll}>
        <MomentsCoverReal
          meName={meName}
          onRefresh={reload}
          onPublish={onPublish}
          publishing={publishing}
          unread={unread}
          onOpenNotifications={() => setNotifOpen(true)}
        />
        <div className="moments__feed">
          {loading ? (
            <SecondaryLoading text="正在加载动态…" />
          ) : error ? (
            <SecondaryError error={error} onRetry={reload} />
          ) : posts.length === 0 ? (
            <SecondaryEmpty text="暂无动态" />
          ) : (
            <>
              {posts.map((p) => (
                <RealPostCard key={p.id} post={p} onToggleLike={toggleLike} onComment={sendComment} />
              ))}
              <div className="moments__feed-bottom" data-testid="moments-feed-bottom" aria-live="polite">
                {loadingMore ? (
                  <span className="moments__feed-status">正在加载更多…</span>
                ) : moreError ? (
                  <button type="button" className="moments__feed-retry" onClick={() => void loadMore()}>
                    加载失败，点击重试
                  </button>
                ) : hasMore ? (
                  <span className="moments__feed-status">上拉加载更多</span>
                ) : (
                  <span className="moments__feed-status">没有更多了</span>
                )}
              </div>
            </>
          )}
        </div>
      </div>
      <NotificationCenter open={notifOpen} onClose={() => setNotifOpen(false)} onUnreadChange={setUnread} />
    </div>
  );
}
