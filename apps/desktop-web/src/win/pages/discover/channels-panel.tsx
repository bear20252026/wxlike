import { useCallback, useEffect, useState } from "react";
import { Btn, useToast } from "../../ui";
import {
  getChannelClient,
  type ChannelComment,
  type ChannelFeedMode,
  type ChannelVideo,
} from "../../service";
import { serviceErrorCode } from "../../shell/conversation-actions";

function errText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e && typeof (e as { message?: unknown }).message === "string") {
    return (e as { message: string }).message;
  }
  return String(e);
}

function fmtDuration(ms: number): string {
  const sec = Math.max(0, Math.round(ms / 1000));
  return `${Math.floor(sec / 60)}:${String(sec % 60).padStart(2, "0")}`;
}

/**
 * 视频号面板：feed / 点赞 / 关注 / 评论均走 channel.* 真实动作。
 * 播放器由 G04 承担且服务端 channel.play 明确 NOT_IMPLEMENTED，所以这里不显示
 * 假播放按钮，只标注“播放器未接入”。
 */
export function ChannelsPanel() {
  const toast = useToast();
  const [mode, setMode] = useState<ChannelFeedMode>("hot");
  const [items, setItems] = useState<ChannelVideo[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [ranking, setRanking] = useState("");
  const [loading, setLoading] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const [commentsFor, setCommentsFor] = useState<string | null>(null);
  const [comments, setComments] = useState<ChannelComment[]>([]);
  const [commentText, setCommentText] = useState("");
  const [commentBusy, setCommentBusy] = useState(false);
  const [liked, setLiked] = useState<Record<string, boolean>>({});
  const [followed, setFollowed] = useState<Record<string, boolean>>({});

  const load = useCallback(
    async (append: boolean, cursor: string | null) => {
      setLoading(true);
      setError(null);
      try {
        const page = await getChannelClient().feed(mode, append ? cursor : null, 20);
        setItems((prev) => (append ? [...prev, ...page.items] : page.items));
        setNextCursor(page.nextCursor);
        setHasMore(page.hasMore);
        setRanking(page.ranking);
      } catch (e) {
        setError(errText(e));
      } finally {
        setLoading(false);
      }
    },
    [mode],
  );

  useEffect(() => {
    void load(false, null);
  }, [load, reloadKey]);

  const runItem = async (id: string, label: string, fn: () => Promise<void>) => {
    if (busyId) return;
    setBusyId(id);
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(errText(e));
      toast(`${label}失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusyId(null);
    }
  };

  const openComments = async (videoId: string) => {
    if (commentsFor === videoId) {
      setCommentsFor(null);
      return;
    }
    setCommentsFor(videoId);
    setComments([]);
    setCommentText("");
    setCommentBusy(true);
    setError(null);
    try {
      const page = await getChannelClient().comments(videoId, null, 30);
      setComments(page.items);
    } catch (e) {
      setError(errText(e));
    } finally {
      setCommentBusy(false);
    }
  };

  const submitComment = async (videoId: string) => {
    const text = commentText.trim();
    if (!text || commentBusy) return;
    setCommentBusy(true);
    setError(null);
    try {
      const created = await getChannelClient().comment(videoId, text);
      setComments((prev) => [...prev, created]);
      setCommentText("");
      setItems((prev) => prev.map((v) => (v.id === videoId ? { ...v, commentCount: v.commentCount + 1 } : v)));
    } catch (e) {
      setError(errText(e));
      toast(`评论失败（${serviceErrorCode(e)}）`);
    } finally {
      setCommentBusy(false);
    }
  };

  return (
    <div className="wx-content" style={{ padding: 16, overflow: "auto" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 8, marginBottom: 12, flexWrap: "wrap" }}>
        <strong style={{ fontSize: 16 }}>视频号</strong>
        {(["hot", "recommend", "follow"] as ChannelFeedMode[]).map((m) => (
          <Btn key={m} size="sm" variant={mode === m ? "primary" : "ghost"} disabled={loading} onClick={() => setMode(m)}>
            {m === "hot" ? "热门" : m === "recommend" ? "推荐" : "关注"}
          </Btn>
        ))}
        <span style={{ flex: 1 }} />
        <Btn size="sm" variant="ghost" disabled={loading} onClick={() => setReloadKey((k) => k + 1)}>
          刷新
        </Btn>
      </div>
      <div style={{ fontSize: 12, color: "var(--wx-text-tertiary)", marginBottom: 10 }}>
        排序：{ranking || mode} · 播放器/转码流尚未接入（服务端 channel.play 返回 NOT_IMPLEMENTED），此处只展示元数据与互动。
      </div>
      {error ? <div style={{ color: "var(--wx-danger)", fontSize: 12, marginBottom: 8 }}>{error}</div> : null}
      {loading && items.length === 0 ? (
        <div style={{ color: "var(--wx-text-tertiary)" }}>加载中…</div>
      ) : null}
      {!loading && items.length === 0 && !error ? (
        <div style={{ color: "var(--wx-text-tertiary)" }}>暂无视频</div>
      ) : null}
      <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
        {items.map((v) => {
          const isLiked = liked[v.id] ?? v.myLiked ?? false;
          const isFollowed = followed[v.authorId] ?? v.myFollowingCreator ?? false;
          const busy = busyId === v.id;
          return (
            <div key={v.id} style={{ border: "1px solid var(--wx-border-divider)", borderRadius: 8, padding: 12 }}>
              <div style={{ fontWeight: 600 }}>{v.caption || "（无标题）"}</div>
              <div style={{ fontSize: 12, color: "var(--wx-text-tertiary)", margin: "4px 0 8px" }}>
                作者 {v.authorId || "—"} · {fmtDuration(v.durationMs)} · 赞 {v.likeCount} · 评论 {v.commentCount}
                {v.publishedAt ? ` · ${new Date(v.publishedAt).toLocaleString()}` : ""}
              </div>
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                <Btn
                  size="sm"
                  disabled={busy}
                  onClick={() =>
                    void runItem(v.id, isLiked ? "取消赞" : "点赞", async () => {
                      const res = isLiked
                        ? await getChannelClient().unlike(v.id)
                        : await getChannelClient().like(v.id);
                      setLiked((prev) => ({ ...prev, [v.id]: res.liked }));
                      setItems((prev) => prev.map((x) => (x.id === v.id ? { ...x, likeCount: res.likeCount } : x)));
                    })
                  }
                >
                  {isLiked ? "取消赞" : "赞"}
                </Btn>
                <Btn
                  size="sm"
                  disabled={busy}
                  onClick={() =>
                    void runItem(v.id, isFollowed ? "取消关注" : "关注", async () => {
                      const res = isFollowed
                        ? await getChannelClient().unfollow(v.authorId)
                        : await getChannelClient().follow(v.authorId);
                      setFollowed((prev) => ({ ...prev, [v.authorId]: res.following }));
                    })
                  }
                >
                  {isFollowed ? "取消关注" : "关注作者"}
                </Btn>
                <Btn size="sm" variant="ghost" onClick={() => void openComments(v.id)}>
                  {commentsFor === v.id ? "收起评论" : "查看评论"}
                </Btn>
              </div>

              {commentsFor === v.id ? (
                <div style={{ marginTop: 10, borderTop: "1px solid var(--wx-border-divider)", paddingTop: 8 }}>
                  {commentBusy && comments.length === 0 ? (
                    <div style={{ fontSize: 12, color: "var(--wx-text-tertiary)" }}>评论加载中…</div>
                  ) : comments.length === 0 ? (
                    <div style={{ fontSize: 12, color: "var(--wx-text-tertiary)" }}>暂无评论</div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: 4, maxHeight: 180, overflow: "auto" }}>
                      {comments.map((c) => (
                        <div key={c.id} style={{ fontSize: 12 }}>
                          <strong>{c.authorName}</strong>：{c.text}
                        </div>
                      ))}
                    </div>
                  )}
                  <div style={{ display: "flex", gap: 6, marginTop: 8 }}>
                    <input
                      className="wx-input"
                      style={{ flex: 1 }}
                      placeholder="写评论…"
                      value={commentText}
                      onChange={(e) => setCommentText(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") void submitComment(v.id);
                      }}
                    />
                    <Btn size="sm" variant="primary" disabled={commentBusy || !commentText.trim()} onClick={() => void submitComment(v.id)}>
                      发表
                    </Btn>
                  </div>
                </div>
              ) : null}
            </div>
          );
        })}
      </div>
      {hasMore ? (
        nextCursor ? (
          <div style={{ marginTop: 12 }}>
            <Btn size="sm" disabled={loading} onClick={() => void load(true, nextCursor)}>
              加载更多
            </Btn>
          </div>
        ) : (
          <div style={{ marginTop: 12, fontSize: 12, color: "var(--wx-text-tertiary)" }}>
            当前后端未返回分页游标（PG offset 分页尚未映射到游标），仅展示首批结果。
          </div>
        )
      ) : null}
    </div>
  );
}
