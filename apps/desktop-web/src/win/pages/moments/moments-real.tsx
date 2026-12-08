/**
 * 朋友圈（动态）真实链路（Wave 1 二级页 D 路）。
 *
 * 仅在 isDemoMode() === false 挂载；演示态由 moments-view.tsx 原 fixture 分支渲染。
 * - moment.feed 真实投影 + 加载/空/错误态；
 * - moment.publish / moment.like|unlike / moment.comment 真实写，乐观更新失败回滚并提示；
 * - 桥未提供的能力（通知中心等）在页面上明确禁用/标注，不做假交互。
 */
import { useCallback, useEffect, useState } from "react";
import { Icon } from "../../icons";
import { Avatar, Btn, useToast } from "../../ui";
import { useAuth, ServiceError } from "../../service";
import { MomIcon } from "./moments-icons";
import {
  commentMoment,
  likeMoment,
  listMoments,
  publishMoment,
  unlikeMoment,
  type MomentPost,
} from "./moments-api";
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

function useMoments() {
  const [posts, setPosts] = useState<MomentPost[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<ServiceError | null>(null);
  const [reloadKey, setReloadKey] = useState(0);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const rows = await listMoments();
      setPosts(rows);
    } catch (e) {
      setError(toServiceError(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, reloadKey]);

  const reload = useCallback(() => setReloadKey((k) => k + 1), []);

  const publish = useCallback(
    async (text: string) => {
      await publishMoment(text);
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

  return { posts, loading, error, load, reload, publish, toggleLike, sendComment };
}

/* ---------------- 封面 ---------------- */
function MomentsCoverReal({
  meName,
  onRefresh,
  onPublish,
  publishing,
}: {
  meName: string;
  onRefresh: () => void;
  onPublish: (text: string) => Promise<void>;
  publishing: boolean;
}) {
  const [composing, setComposing] = useState(false);
  const [text, setText] = useState("");
  const [publishError, setPublishError] = useState<ServiceError | null>(null);

  const submit = async () => {
    const value = text.trim();
    if (!value) return;
    setPublishError(null);
    try {
      await onPublish(value);
      setText("");
      setComposing(false);
    } catch (e) {
      setPublishError(toServiceError(e));
    }
  };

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
          title="当前版本未实现通知中心"
          disabled
          style={{ opacity: 0.5, cursor: "not-allowed" }}
        >
          <Icon name="bell" size={18} />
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
            width: 320,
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
            placeholder="发表动态…"
            value={text}
            onChange={(e) => setText(e.target.value)}
            aria-label="动态内容"
            style={{ resize: "vertical" }}
          />
          {publishError && <InlineError error={publishError} />}
          <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 8 }}>
            <Btn size="sm" onClick={() => setComposing(false)} disabled={publishing}>
              取消
            </Btn>
            <Btn size="sm" variant="primary" disabled={!text.trim() || publishing} onClick={() => void submit()}>
              {publishing ? "发布中…" : "发布"}
            </Btn>
          </div>
        </div>
      )}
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

        {post.imageCount > 0 && (
          <div className="moment__imgs">
            {Array.from({ length: Math.min(post.imageCount, 9) }).map((_, i) => (
              <div key={i} className="moment__img">
                <Icon name="image" size={28} />
              </div>
            ))}
          </div>
        )}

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
  const { posts, loading, error, reload, publish, toggleLike, sendComment } = useMoments();
  const [publishing, setPublishing] = useState(false);
  const meName = auth.account?.name ?? "我";

  const onPublish = async (text: string) => {
    setPublishing(true);
    try {
      await publish(text);
    } finally {
      setPublishing(false);
    }
  };

  return (
    <div className="wx-content moments">
      <div className="moments__scroll">
        <MomentsCoverReal meName={meName} onRefresh={reload} onPublish={onPublish} publishing={publishing} />
        <div className="moments__feed">
          {loading ? (
            <SecondaryLoading text="正在加载动态…" />
          ) : error ? (
            <SecondaryError error={error} onRetry={reload} />
          ) : posts.length === 0 ? (
            <SecondaryEmpty text="暂无动态" />
          ) : (
            posts.map((p) => (
              <RealPostCard key={p.id} post={p} onToggleLike={toggleLike} onComment={sendComment} />
            ))
          )}
        </div>
      </div>
    </div>
  );
}
