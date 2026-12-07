/**
 * G05-05 统一搜索页（跨实体：人/群/消息/内容/收藏）。
 *
 * 只经 features/search/actions.ts 调 search.content / search.trends：
 * - 服务端 wxlike-search SearchService 多 Provider 归并，**先授权后投影**，
 *   无权限内容不会出现在结果里（前端不做本地过滤，避免越权探测）；
 * - 热搜无真实热度源时服务端回 available=false / not_implemented，本页显示真实原因，
 *   绝不渲染伪造榜单；
 * - 游标分页 next_cursor。
 *
 * W1 待注册：挂到 shell 路由（如 /search），把 search.* 登记进 ACTIONS，
 * 并在组合根注入 setSearchDispatcher(core)。
 */

import { useCallback, useEffect, useState } from "react";
import {
  fetchTrends,
  searchContent,
  searchErrorText,
  type SearchHit,
  type TrendsResult,
} from "./actions";
import { Banner, EmptyState, GhostButton, PrimaryButton, Spinner, formatTime } from "../content/ui";

const SCOPES: Array<{ key: string; label: string }> = [
  { key: "", label: "全部" },
  { key: "person", label: "人" },
  { key: "group", label: "群" },
  { key: "message", label: "消息" },
  { key: "moment", label: "朋友圈" },
  { key: "article", label: "公众号" },
  { key: "video", label: "视频号" },
  { key: "status", label: "状态" },
  { key: "favorite", label: "收藏" },
];

export function UnifiedSearchPage() {
  const [query, setQuery] = useState("");
  const [scope, setScope] = useState("");
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [cursor, setCursor] = useState<string | undefined>(undefined);
  const [hasMore, setHasMore] = useState(false);
  const [searched, setSearched] = useState(false);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [trends, setTrends] = useState<TrendsResult | null>(null);
  const [trendsLoading, setTrendsLoading] = useState(true);

  const loadTrends = useCallback(async () => {
    setTrendsLoading(true);
    try {
      setTrends(await fetchTrends(10));
    } catch (err) {
      setTrends({ available: false, reason: searchErrorText(err) });
    } finally {
      setTrendsLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadTrends();
  }, [loadTrends]);

  const runSearch = useCallback(
    async (append = false) => {
      const q = query.trim();
      if (!q) {
        setError("请输入搜索词");
        return;
      }
      if (append) setLoadingMore(true);
      else setLoading(true);
      setError(null);
      try {
        const scopes = scope ? [scope] : [];
        const data = await searchContent(q, scopes, append ? cursor : undefined, 20);
        setHits((prev) => (append ? [...prev, ...data.items] : data.items));
        setCursor(data.next_cursor);
        setHasMore(Boolean(data.has_more));
        setSearched(true);
      } catch (err) {
        setError(searchErrorText(err));
      } finally {
        setLoading(false);
        setLoadingMore(false);
      }
    },
    [query, scope, cursor],
  );

  return (
    <div className="mx-auto max-w-2xl space-y-4 p-4">
      <header>
        <h1 className="text-lg font-semibold text-zinc-800">统一搜索</h1>
        <p className="text-xs text-zinc-500">人 / 群 / 消息 / 朋友圈 / 公众号 / 视频号 / 状态 / 收藏 · 先授权后投影</p>
      </header>

      <form
        className="flex gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          void runSearch(false);
        }}
      >
        <input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="搜索联系人、群、消息、内容、收藏…"
          className="flex-1 rounded-lg border border-zinc-200 px-3 py-2 text-sm"
        />
        <PrimaryButton type="submit" busy={loading}>搜索</PrimaryButton>
      </form>

      <div className="flex flex-wrap gap-2">
        {SCOPES.map((s) => (
          <button
            key={s.key || "all"}
            type="button"
            onClick={() => setScope(s.key)}
            className={`rounded-full border px-3 py-1 text-xs ${
              scope === s.key ? "border-emerald-600 bg-emerald-50 text-emerald-700" : "border-zinc-200 text-zinc-600 hover:bg-zinc-50"
            }`}
          >
            {s.label}
          </button>
        ))}
      </div>

      {error ? <Banner tone="error" text={error} /> : null}

      {loading ? (
        <div className="flex justify-center py-8"><Spinner /></div>
      ) : searched ? (
        hits.length === 0 ? (
          <EmptyState title="没有可展示的结果" hint="无权限内容不会出现；换个关键词或范围试试" />
        ) : (
          <ul className="space-y-2">
            {hits.map((h) => (
              <li key={`${h.kind}-${h.id}`} className="rounded-xl border border-zinc-200 bg-white p-3">
                <div className="flex items-center gap-2">
                  <span className="rounded bg-zinc-100 px-1.5 py-0.5 text-[10px] text-zinc-500">{h.kind}</span>
                  <span className="truncate text-sm font-medium text-zinc-800">{h.title || h.id}</span>
                  {h.created_at ? <span className="ml-auto text-xs text-zinc-400">{formatTime(h.created_at)}</span> : null}
                </div>
                {h.snippet ? <p className="mt-1 line-clamp-2 text-xs text-zinc-600">{h.snippet}</p> : null}
              </li>
            ))}
          </ul>
        )
      ) : null}

      {hasMore ? (
        <div className="flex justify-center">
          <GhostButton onClick={() => void runSearch(true)} disabled={loadingMore}>
            {loadingMore ? "加载中…" : "加载更多"}
          </GhostButton>
        </div>
      ) : null}

      <section className="rounded-xl border border-zinc-200 bg-white p-3">
        <div className="mb-2 flex items-center justify-between">
          <h2 className="text-sm font-semibold text-zinc-800">热搜</h2>
          <GhostButton onClick={() => void loadTrends()}>刷新</GhostButton>
        </div>
        {trendsLoading ? (
          <div className="flex justify-center py-4"><Spinner /></div>
        ) : trends && trends.available && trends.terms && trends.terms.length > 0 ? (
          <ol className="space-y-1">
            {trends.terms.map((t, i) => (
              <li key={t.term} className="flex items-center gap-2 text-sm">
                <span className={`w-5 text-center text-xs font-semibold ${i < 3 ? "text-red-500" : "text-zinc-400"}`}>{i + 1}</span>
                <span className="text-zinc-700">{t.term}</span>
                <span className="ml-auto text-xs text-zinc-400">{t.distinct_authors ?? 0} 位作者 · {t.doc_count ?? 0} 篇</span>
              </li>
            ))}
          </ol>
        ) : (
          <Banner
            tone="info"
            text={
              trends?.reason
                ? `热搜暂不可用：${trends.reason}`
                : "热搜暂不可用：未接入真实热度聚合源，不展示伪造榜单。"
            }
          />
        )}
      </section>
    </div>
  );
}
