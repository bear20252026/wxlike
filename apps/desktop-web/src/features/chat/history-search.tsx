import { useState } from "react";
import { Search, CornerDownLeft, History } from "lucide-react";
import { useCoreAction } from "../../shell/store";
import { Button, Dialog, EmptyState, LoadingState } from "../../shell/ui";
import { CHAT_ACTIONS, errorText, isNotImplementedError, type HistorySearchData, type HistorySearchHit } from "./actions";
import { formatRelative } from "./format";

/**
 * 本地历史搜索 + 跳转定位。
 *
 * 搜索走 `messaging.history.search`（桥当前在线时代理服务端 /api/search/messages；
 * 离线本地检索待 wxlike-features-messaging 接线，桥会回 NOT_IMPLEMENTED，这里如实展示）。
 * 点击命中调用 `onJump(conv_id, seq)`，由 ChatView 调 `messaging.history.jump` 定位。
 */
export function HistorySearchDialog({
  open,
  onClose,
  convId,
  onJump,
}: {
  open: boolean;
  onClose: () => void;
  convId?: string;
  onJump: (convId: string, seq: number) => void;
}) {
  const dispatch = useCoreAction();
  const [query, setQuery] = useState("");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [hits, setHits] = useState<HistorySearchHit[]>([]);
  const [searched, setSearched] = useState(false);

  const runSearch = async () => {
    const q = query.trim();
    if (!q || loading) return;
    setLoading(true);
    setError(null);
    setSearched(true);
    const response = await dispatch<HistorySearchData>(
      CHAT_ACTIONS.historySearch,
      { query: q, conv_id: convId || undefined, limit: 50 },
      { silent: true },
    );
    setLoading(false);
    if (response.ok) {
      setHits(response.data.items ?? []);
    } else {
      setHits([]);
      setError(
        isNotImplementedError(response.error)
          ? "本地历史搜索尚未在桌面桥接通（NOT_IMPLEMENTED）。在线搜索由核心代理服务端检索；离线本机检索待注册 wxlike-features-messaging。"
          : errorText(response.error, "搜索失败，请稍后重试。"),
      );
    }
  };

  const jump = (hit: HistorySearchHit) => {
    onJump(hit.conv_id, hit.seq);
    onClose();
  };

  return (
    <Dialog
      open={open}
      title="搜索本地历史"
      description={convId ? "仅在当前会话内检索；点击结果跳转到对应消息位置。" : "检索本机已合并的历史消息；点击结果跳转到对应会话位置。"}
      onClose={onClose}
      width={460}
    >
      <div className="flex h-8 items-center gap-1.5 rounded-md border border-[var(--line-strong)] bg-[var(--surface)] px-2.5">
        <Search size={12} className="shrink-0 text-[var(--muted)]" />
        <input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && void runSearch()}
          placeholder="输入关键词，回车搜索"
          aria-label="本地历史关键词"
          className="w-full bg-transparent text-[11px] text-[var(--ink)] outline-none placeholder:text-[var(--muted)]"
          data-testid="history-search-input"
        />
        <Button size="sm" variant="ghost" pending={loading} onClick={() => void runSearch()} data-testid="history-search-run">
          搜索
        </Button>
      </div>

      <div className="mt-2 max-h-[300px] overflow-y-auto scrollbar-thin">
        {loading ? (
          <LoadingState label="正在检索历史…" />
        ) : error ? (
          <div className="rounded-md border border-[var(--danger)]/30 bg-[var(--danger)]/5 px-3 py-2 text-[10.5px] leading-relaxed text-[var(--danger)]" data-testid="history-search-error">
            {error}
          </div>
        ) : !searched ? (
          <EmptyState icon={<History size={18} />} title="输入关键词开始搜索" description="搜索结果来自本机历史库与在线服务端检索。" />
        ) : hits.length === 0 ? (
          <EmptyState title="没有匹配的历史消息" description="换个关键词，或确认该会话已同步到本机。" />
        ) : (
          <ul className="space-y-1">
            {hits.map((hit) => (
              <li key={`${hit.msg_id}-${hit.seq}`}>
                <button
                  type="button"
                  onClick={() => jump(hit)}
                  className="flex w-full items-start gap-2 rounded-md px-2 py-1.5 text-left hover:bg-[var(--surface-3)]"
                  data-testid={`history-hit-${hit.msg_id}`}
                >
                  <CornerDownLeft size={12} className="mt-0.5 shrink-0 text-[var(--muted)]" />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[11px] text-[var(--ink)]">{hit.snippet || "(无文本内容)"}</span>
                    <span className="mt-0.5 block text-[9px] text-[var(--muted)]">
                      {hit.conv_id} · seq {hit.seq} · {hit.sender || "未知发送者"} · {formatRelative(new Date(hit.sent_at_ms).toISOString())}
                    </span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
    </Dialog>
  );
}
