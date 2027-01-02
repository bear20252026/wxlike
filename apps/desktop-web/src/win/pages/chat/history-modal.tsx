import { useEffect, useState } from "react";
import { Btn, Modal, useToast } from "../../ui";
import {
  getHistoryClient,
  type HistoryHit,
  type HistoryJumpWindow,
  type LocalHistoryMessage,
  type RetentionPolicy,
} from "../../service";
import { serviceErrorCode } from "../../shell/conversation-actions";

function describeError(e: unknown): string {
  if (e && typeof e === "object" && "message" in e && typeof (e as { message?: unknown }).message === "string") {
    return (e as { message: string }).message;
  }
  return String(e);
}

function fmtTime(ms: number): string {
  if (!ms) return "—";
  try {
    return new Date(ms).toLocaleString();
  } catch {
    return String(ms);
  }
}

function bodyPreview(msg: LocalHistoryMessage): string {
  const b = msg.body;
  if (typeof b.text === "string" && b.text) return b.text;
  if (typeof b.kind === "string") {
    if (b.kind === "image") return "[图片]";
    if (b.kind === "file") return `[文件] ${typeof b.name === "string" ? b.name : ""}`.trim();
    if (b.kind === "voice") return "[语音]";
    if (b.kind === "sticker") return "[贴纸]";
    if (b.kind === "video") return "[视频]";
    return `[${b.kind}]`;
  }
  return JSON.stringify(b);
}

/**
 * 会话内历史：服务端搜索（/api/conv/{conv}/search，不跨会话）+ 本地历史分页/跳转
 * （本机 SQLite，离线可用）+ 本机会话保留策略。所有结果来自桥返回，绝不伪造。
 */
export function HistoryModal({
  open,
  onClose,
  chatId,
}: {
  open: boolean;
  onClose: () => void;
  chatId: string;
}) {
  const toast = useToast();
  const [tab, setTab] = useState<"search" | "local" | "retention">("search");
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<HistoryHit[]>([]);
  const [nextBefore, setNextBefore] = useState<number | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [jump, setJump] = useState<HistoryJumpWindow | null>(null);
  const [local, setLocal] = useState<LocalHistoryMessage[]>([]);
  const [localNext, setLocalNext] = useState<number | null>(null);
  const [localHasMore, setLocalHasMore] = useState(false);
  const [policy, setPolicy] = useState<RetentionPolicy | null>(null);
  const [days, setDays] = useState("180");
  const [max, setMax] = useState("10000");
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);

  useEffect(() => {
    if (!open || !chatId) return;
    let cancelled = false;
    setError(null);
    setJump(null);
    setHits([]);
    setNextBefore(null);
    setHasMore(false);
    setLoading(true);
    getHistoryClient()
      .page(chatId, 0, 30)
      .then((page) => {
        if (cancelled) return;
        setLocal(page.items);
        setLocalNext(page.nextBeforeSeq);
        setLocalHasMore(page.hasMore);
      })
      .catch((e) => {
        if (!cancelled) setError(describeError(e));
      })
      .then(() =>
        getHistoryClient().retentionGet(chatId).then((p) => {
          if (cancelled) return;
          setPolicy(p);
          setDays(String(p.retentionDays));
          setMax(String(p.maxMessages));
        }),
      )
      .catch(() => undefined)
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [open, chatId, reloadKey]);

  const doSearch = async (append = false) => {
    const q = query.trim();
    if (!q) {
      setError("请输入搜索关键词");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const page = await getHistoryClient().search(chatId, q, {
        limit: 30,
        beforeSeq: append ? nextBefore ?? undefined : undefined,
      });
      setHits((prev) => (append ? [...prev, ...page.items] : page.items));
      setNextBefore(page.nextBeforeSeq);
      setHasMore(page.hasMore);
      if (!append) setJump(null);
    } catch (e) {
      setError(describeError(e));
      toast(`搜索失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusy(false);
    }
  };

  const doJump = async (seq: number) => {
    setBusy(true);
    setError(null);
    try {
      const win = await getHistoryClient().jump(chatId, seq);
      setJump(win);
    } catch (e) {
      setError(describeError(e));
      toast(`跳转失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusy(false);
    }
  };

  const doLoadLocal = async () => {
    setBusy(true);
    setError(null);
    try {
      const page = await getHistoryClient().page(chatId, localNext ?? 0, 30);
      setLocal((prev) => [...page.items, ...prev]);
      setLocalNext(page.nextBeforeSeq);
      setLocalHasMore(page.hasMore);
    } catch (e) {
      setError(describeError(e));
      toast(`加载历史失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusy(false);
    }
  };

  const doSaveRetention = async () => {
    const d = Number(days);
    const m = Number(max);
    if (!Number.isInteger(d) || d < 0 || d > 3650) {
      setError("保留天数必须是 0~3650 的整数");
      return;
    }
    if (!Number.isInteger(m) || m < 0 || m > 1_000_000) {
      setError("最大消息数必须是 0~1000000 的整数");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const next = await getHistoryClient().retentionSet(chatId, {
        retentionDays: d,
        maxMessages: m,
      });
      setPolicy(next);
      toast("保留策略已保存");
    } catch (e) {
      setError(describeError(e));
      toast(`保存失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal open={open} onClose={onClose} title="聊天记录" width={520}>
      <div style={{ display: "flex", flexDirection: "column", gap: 10, fontSize: 13 }}>
        <div style={{ display: "flex", gap: 6 }}>
          <Btn size="sm" variant={tab === "search" ? "primary" : "ghost"} onClick={() => setTab("search")}>
            会话内搜索
          </Btn>
          <Btn size="sm" variant={tab === "local" ? "primary" : "ghost"} onClick={() => setTab("local")}>
            本地历史
          </Btn>
          <Btn size="sm" variant={tab === "retention" ? "primary" : "ghost"} onClick={() => setTab("retention")}>
            保留策略
          </Btn>
          <span style={{ flex: 1 }} />
          <Btn size="sm" variant="ghost" disabled={busy || loading} onClick={() => setReloadKey((k) => k + 1)}>
            刷新
          </Btn>
        </div>

        {error ? <div style={{ color: "var(--wx-danger)", fontSize: 12 }}>{error}</div> : null}

        {tab === "search" ? (
          <>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                className="wx-input"
                style={{ flex: 1 }}
                placeholder="搜索当前会话消息（仅本会话）"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void doSearch(false);
                }}
              />
              <Btn variant="primary" disabled={busy} onClick={() => void doSearch(false)}>
                搜索
              </Btn>
            </div>
            {hits.length > 0 ? (
              <div style={{ display: "flex", flexDirection: "column", gap: 4, maxHeight: 260, overflow: "auto" }}>
                {hits.map((hit) => (
                  <button
                    key={`${hit.seq}-${hit.msgId}`}
                    type="button"
                    className="wx-listrow"
                    style={{ textAlign: "left", padding: "6px 8px", border: "1px solid var(--wx-border-divider)", borderRadius: 6 }}
                    disabled={busy}
                    onClick={() => void doJump(hit.seq)}
                  >
                    <div style={{ fontSize: 12, color: "var(--wx-text-tertiary)" }}>
                      {hit.sender} · seq {hit.seq} · {fmtTime(hit.sentAtMs)}
                    </div>
                    <div>{hit.snippet}</div>
                  </button>
                ))}
              </div>
            ) : (
              <div style={{ color: "var(--wx-text-tertiary)", fontSize: 12 }}>
                {loading ? "加载中…" : query.trim() ? "暂无命中（可点击搜索）" : "输入关键词搜索当前会话；服务端按成员权限过滤。"}
              </div>
            )}
            {hasMore ? (
              <Btn size="sm" disabled={busy} onClick={() => void doSearch(true)}>
                加载更多搜索结果
              </Btn>
            ) : null}
          </>
        ) : null}

        {tab === "local" ? (
          <>
            <div style={{ fontSize: 12, color: "var(--wx-text-tertiary)" }}>
              本机 SQLite 增量历史（离线可用）。{localHasMore ? "向下加载更早消息。" : "已到最早。"}
            </div>
            {local.length === 0 ? (
              <div style={{ color: "var(--wx-text-tertiary)", fontSize: 12 }}>本地暂无缓存消息</div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: 4, maxHeight: 300, overflow: "auto" }}>
                {local.map((m) => (
                  <div key={`${m.seq}-${m.msgId}`} style={{ padding: "5px 8px", border: "1px solid var(--wx-border-divider)", borderRadius: 6 }}>
                    <div style={{ fontSize: 11, color: "var(--wx-text-tertiary)" }}>
                      seq {m.seq} · {m.sender} · {fmtTime(m.sentAtMs)}
                    </div>
                    <div>{bodyPreview(m)}</div>
                  </div>
                ))}
              </div>
            )}
            {localHasMore ? (
              <Btn size="sm" disabled={busy} onClick={() => void doLoadLocal()}>
                加载更早的本地消息
              </Btn>
            ) : null}
          </>
        ) : null}

        {tab === "retention" ? (
          <>
            <div style={{ fontSize: 12, color: "var(--wx-text-tertiary)", lineHeight: 1.6 }}>
              当前策略来源：{policy?.source ?? "读取中…"}（本机会话保留；0 表示不限制对应维度）
            </div>
            <label style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span style={{ width: 90 }}>保留天数</span>
              <input className="wx-input" value={days} onChange={(e) => setDays(e.target.value)} />
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span style={{ width: 90 }}>最大消息数</span>
              <input className="wx-input" value={max} onChange={(e) => setMax(e.target.value)} />
            </label>
            <div>
              <Btn variant="primary" disabled={busy} onClick={() => void doSaveRetention()}>
                保存保留策略
              </Btn>
            </div>
          </>
        ) : null}

        {jump ? (
          <div style={{ borderTop: "1px solid var(--wx-border-divider)", paddingTop: 8 }}>
            <div style={{ fontWeight: 600, marginBottom: 4 }}>
              跳转窗口（目标 seq {jump.targetSeq}，{jump.targetIndex == null ? "目标不在本地缓存" : `本地索引 ${jump.targetIndex}`}）
            </div>
            <div style={{ display: "flex", flexDirection: "column", gap: 4, maxHeight: 200, overflow: "auto" }}>
              {jump.items.map((m) => (
                <div
                  key={`${m.seq}-${m.msgId}`}
                  style={{
                    padding: "4px 8px",
                    borderRadius: 6,
                    border: m.seq === jump.targetSeq ? "1px solid var(--wx-brand)" : "1px solid var(--wx-border-divider)",
                  }}
                >
                  <span style={{ fontSize: 11, color: "var(--wx-text-tertiary)" }}>
                    {m.sender} · seq {m.seq} · {fmtTime(m.sentAtMs)}
                  </span>
                  <div>{bodyPreview(m)}</div>
                </div>
              ))}
            </div>
          </div>
        ) : null}
      </div>
    </Modal>
  );
}
