import { useState } from "react";
import { Icon } from "../../icons";
import { Avatar, Btn, useToast } from "../../ui";
import { isDemoMode } from "../../demo";
import { MOMENTS_POSTS, type MomentPost } from "./moments-data";
import { MomIcon } from "./moments-icons";
import { MomentsReal } from "./moments-real";
import "./moments.css";

/* ---------------- 封面 ---------------- */
function MomentsCover() {
  const toast = useToast();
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
        <button type="button" className="moments__cover-btn" aria-label="刷新动态" title="刷新" onClick={() => toast("刷新动态（演示态）")}>
          <MomIcon name="refresh" size={18} />
        </button>
        <button type="button" className="moments__cover-btn" aria-label="通知" title="通知" onClick={() => toast("暂无新通知")}>
          <Icon name="bell" size={18} />
        </button>
        <button type="button" className="moments__cover-btn" aria-label="发布动态" title="发布动态" onClick={() => toast("发布动态（演示态）")}>
          <MomIcon name="camera" size={18} />
        </button>
      </div>
      <div className="moments__cover-me">
        <span className="moments__cover-name">Bear</span>
        <span className="moments__cover-avatar">
          <Avatar name="Bear" size={48} radius={6} />
        </span>
      </div>
    </div>
  );
}

/* ---------------- 单条动态 ---------------- */
function PostCard({ post }: { post: MomentPost }) {
  const [open, setOpen] = useState(false);
  const [liked, setLiked] = useState(false);
  const [likes, setLikes] = useState<string[]>(post.likes);
  const [comments, setComments] = useState(post.comments);
  const [draft, setDraft] = useState("");

  const toggleLike = () => {
    if (liked) {
      setLiked(false);
      setLikes((ls) => ls.filter((n) => n !== "Bear"));
    } else {
      setLiked(true);
      setLikes((ls) => (ls.includes("Bear") ? ls : [...ls, "Bear"]));
    }
  };

  const sendComment = () => {
    const text = draft.trim();
    if (!text) return;
    setComments((cs) => [...cs, { who: "Bear", text }]);
    setDraft("");
    setOpen(true);
  };

  const showPanel = open || liked;

  return (
    <article className="moment">
      <Avatar name={post.avatarName} size={40} radius={4} />
      <div className="moment__body">
        <div className="moment__name">{post.author}</div>
        <p className="moment__text">{post.text}</p>

        {post.imageCount > 0 && (
          <div className="moment__imgs">
            {Array.from({ length: post.imageCount }).map((_, i) => (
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
            <button type="button" className={"moment__act" + (liked ? " is-liked" : "")} onClick={toggleLike}>
              <MomIcon name="heart" size={14} filled={liked} />
              {liked ? "已赞" : "赞"}
            </button>
            <button type="button" className="moment__act" onClick={() => setOpen(true)}>
              <MomIcon name="comment" size={14} />
              评论
            </button>
          </div>
        )}

        {showPanel && (
          <div className="moment__panel">
            {likes.length > 0 && (
              <div className="moment__likes">
                <MomIcon name="heart" size={13} filled />
                <span>{likes.join("、")}</span>
              </div>
            )}
            {comments.length > 0 && (
              <div className="moment__comments">
                {comments.map((c, i) => (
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
                    sendComment();
                  }
                }}
                aria-label="评论输入"
              />
              <Btn size="sm" variant="primary" disabled={!draft.trim()} onClick={sendComment}>
                发送
              </Btn>
            </div>
          </div>
        )}

        {!open && comments.length > 0 && (
          <button type="button" className="moment__more-comments" onClick={() => setOpen(true)}>
            余下{comments.length}条
            <Icon name="chevronRight" size={13} />
          </button>
        )}

        {!open && comments.length === 0 && likes.length > 0 && (
          <button type="button" className="moment__more-comments" onClick={() => setOpen(true)}>
            <MomIcon name="heart" size={13} />
            {likes.length} 人赞过
          </button>
        )}
      </div>
    </article>
  );
}

/* ---------------- 页面出口 ---------------- */
export function MomentsContent() {
  // 演示态：原 fixture 朋友圈（DOM/class 不变）；真实态：moment.feed 等真实链路。
  if (!isDemoMode()) return <MomentsReal />;
  return <MomentsContentDemo />;
}

function MomentsContentDemo() {
  return (
    <div className="wx-content moments">
      <div className="moments__scroll">
        <MomentsCover />
        <div className="moments__feed">
          {MOMENTS_POSTS.map((p) => (
            <PostCard key={p.id} post={p} />
          ))}
        </div>
      </div>
    </div>
  );
}
