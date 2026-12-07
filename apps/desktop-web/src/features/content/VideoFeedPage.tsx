/**
 * G05-04 视频号创作者流（桌面页）。
 *
 * 只经 features/content/actions.ts 的 contentCall 调桥碎片
 * （core_bridge/domains/content.inc g05_content_router）→ /api/v1/content/actions/channel.*
 * → wxlike_content::http::dispatch。
 *
 * 诚实口径：
 * - 三种信息流 follow/hot/recommend 是服务端可解释排序（recommend 首版规则时间序，非 AI）；
 * - 播放权由服务端裁决；桌面播放器未接入时 channel.play 返回 NOT_IMPLEMENTED，
 *   本页把真实原因显示在卡片上，不渲染假播放器/假播放地址；
 * - 发布前视频必须经 G04 转码成功（media_id 由上传/转码流程产生），本页只收集 media_id。
 *
 * W1 待注册：把本组件挂到 shell 路由（如 /content/channels），并把 channel.* 登记进 ACTIONS。
 */

import { useCallback, useEffect, useState } from "react";
import {
  CONTENT_ACTIONS,
  contentCall,
  contentErrorText,
  type FeedItem,
} from "./actions";
import { Banner, EmptyState, GhostButton, PrimaryButton, Spinner, formatTime } from "./ui";

type FeedMode = "follow" | "hot" | "recommend";

interface FeedPage {
  items: FeedItem[];
  next_cursor?: string;
  has_more?: boolean;
}

const MODES: Array<{ key: FeedMode; label: string; hint: string }> = [
  { key: "follow", label: "关注", hint: "已关注创作者" },
  { key: "hot", label: "热门", hint: "点赞+评论热度" },
  { key: "recommend", label: "推荐", hint: "规则排序（非 AI 个性化）" },
];

export function VideoFeedPage() {
  const [mode, setMode] = useState<FeedMode>("follow");
  const [items, setItems] = useState<FeedItem[]>([]);
  const [cursor, setCursor] = useState<string | undefined>(undefined);
  const [hasMore, setHasMore] = useState(false);
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [playNote, setPlayNote] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState<string | null>(null);

  const load = useCallback(async (nextMode: FeedMode, nextCursor?: string, append = false) => {
    if (append) setLoadingMore(true);
    else setLoading(true);
    setError(null);
    try {
      const data = await contentCall<FeedPage>(CONTENT_ACTIONS.channelFeed, {
        mode: nextMode,
        cursor: nextCursor,
        limit: 15,
      });
      setItems((prev) => (append ? [...prev, ...data.items] : data.items));
      setCursor(data.next_cursor);
      setHasMore(Boolean(data.has_more));
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setLoading(false);
      setLoadingMore(false);
    }
  }, []);

  useEffect(() => {
    void load(mode);
  }, [mode, load]);

  const act = async (key: string, action: string, params: Record<string, unknown>) => {
    setBusy(key);
    setError(null);
    try {
      await contentCall(action, params);
      await load(mode, undefined, false);
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setBusy(null);
    }
  };

  const play = async (videoId: string) => {
    setBusy(`play-${videoId}`);
    setPlayNote((prev) => ({ ...prev, [videoId]: "" }));
    try {
      await contentCall(CONTENT_ACTIONS.channelPlay, { video_id: videoId });
    } catch (err) {
      // 播放器缺失 / 无权播放：显示服务端真实原因，不伪造播放。
      setPlayNote((prev) => ({ ...prev, [videoId]: contentErrorText(err) }));
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="mx-auto max-w-2xl space-y-4 p-4">
      <header>
        <h1 className="text-lg font-semibold text-zinc-800">视频号</h1>
        <p className="text-xs text-zinc-500">创作者内容流 · 游标分页 · 播放权服务端裁决</p>
      </header>

      <div className="flex gap-2">
        {MODES.map((m) => (
          <button
            key={m.key}
            type="button"
            title={m.hint}
            onClick={() => setMode(m.key)}
            className={`rounded-full border px-3 py-1 text-sm transition ${
              mode === m.key ? "border-emerald-600 bg-emerald-50 text-emerald-700" : "border-zinc-200 text-zinc-600 hover:bg-zinc-50"
            }`}
          >
            {m.label}
          </button>
        ))}
      </div>

      {error ? <Banner tone="error" text={error} /> : null}

      {loading ? (
        <div className="flex justify-center py-10"><Spinner /></div>
      ) : items.length === 0 ? (
        <EmptyState title="暂无视频" hint="关注创作者或切换到热门/推荐；发布需先经 G04 转码成功" />
      ) : (
        <ul className="space-y-3">
          {items.map((v) => (
            <li key={v.id} className="rounded-xl border border-zinc-200 bg-white p-3">
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0">
                  <p className="truncate text-sm font-medium text-zinc-800">{v.caption || "（无文案）"}</p>
                  <p className="mt-0.5 text-xs text-zinc-400">
                    {v.author_id} · {v.published_at ? formatTime(v.published_at) : ""} · 赞 {v.like_count ?? 0} · 评 {v.comment_count ?? 0}
                  </p>
                </div>
                <GhostButton onClick={() => void play(v.id)} disabled={busy === `play-${v.id}`}>
                  {busy === `play-${v.id}` ? "校验中…" : "播放"}
                </GhostButton>
              </div>
              {playNote[v.id] ? (
                <p role="status" className="mt-2 rounded-lg bg-amber-50 px-2.5 py-1.5 text-xs text-amber-700">
                  {playNote[v.id]}
                </p>
              ) : null}
              <div className="mt-2 flex gap-2">
                <GhostButton onClick={() => void act(`like-${v.id}`, CONTENT_ACTIONS.channelLike, { video_id: v.id })}>
                  点赞
                </GhostButton>
                <GhostButton onClick={() => void act(`follow-${v.id}`, CONTENT_ACTIONS.channelFollow, { creator_id: v.author_id })}>
                  关注作者
                </GhostButton>
              </div>
            </li>
          ))}
        </ul>
      )}

      {hasMore ? (
        <div className="flex justify-center">
          <PrimaryButton busy={loadingMore} onClick={() => void load(mode, cursor, true)}>
            加载更多
          </PrimaryButton>
        </div>
      ) : null}

      <PublishBox onPublished={() => void load(mode)} />
    </div>
  );
}

function PublishBox({ onPublished }: { onPublished: () => void }) {
  const [mediaId, setMediaId] = useState("");
  const [caption, setCaption] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async () => {
    if (!mediaId.trim()) {
      setError("请先填写经 G04 上传并转码成功的 media_id");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await contentCall(CONTENT_ACTIONS.channelPublish, { media_id: mediaId.trim(), caption });
      setMediaId("");
      setCaption("");
      onPublished();
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="rounded-xl border border-zinc-200 bg-white p-3">
      <h2 className="mb-2 text-sm font-semibold text-zinc-800">发布视频</h2>
      <p className="mb-2 text-xs text-zinc-500">
        视频必须已通过 G04 转码（video_refs.state=succeeded）；未转码成功服务端会拒绝发布。
      </p>
      <input
        value={mediaId}
        onChange={(e) => setMediaId(e.target.value)}
        placeholder="media_id（G04 上传/转码产物）"
        className="mb-2 w-full rounded-lg border border-zinc-200 px-3 py-1.5 text-sm"
      />
      <textarea
        value={caption}
        onChange={(e) => setCaption(e.target.value)}
        placeholder="文案（≤2000 字）"
        rows={2}
        className="mb-2 w-full rounded-lg border border-zinc-200 px-3 py-1.5 text-sm"
      />
      {error ? <Banner tone="error" text={error} /> : null}
      <PrimaryButton busy={busy} onClick={() => void submit()}>发布</PrimaryButton>
    </section>
  );
}
