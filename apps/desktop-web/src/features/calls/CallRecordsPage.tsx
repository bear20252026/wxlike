/**
 * G09 通话记录页（call.records.list → GET /api/calls/recent）。
 * 只展示服务端返回的真实记录；空列表就是空，不编造历史。
 * 桥未注册/服务端未挂载时显示真实错误（NOT_IMPLEMENTED/404 等）。
 */

import { useCallback, useEffect, useState } from "react";
import { Banner, EmptyState, GhostButton, Spinner, formatTime } from "../content/ui";
import { CallsClient } from "./core-client";
import { useCallsClient } from "./use-calls-client";
import type { CallRecordData } from "./actions";

export interface CallRecordsPageProps {
  client?: CallsClient;
  limit?: number;
}

export function CallRecordsPage({ client: injected, limit = 50 }: CallRecordsPageProps) {
  const hookClient = useCallsClient();
  const client = injected ?? hookClient;
  const [records, setRecords] = useState<CallRecordData[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");

  const load = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      const resp = await client.recordsList(limit);
      if (!resp.ok) {
        setError(resp.error.message);
        setRecords(null);
        return;
      }
      const data = resp.data ?? {};
      const list = Array.isArray(data.records)
        ? data.records
        : Array.isArray(data.items)
          ? data.items
          : [];
      setRecords(list as CallRecordData[]);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [client, limit]);

  useEffect(() => {
    void load();
  }, [load]);

  return (
    <section className="space-y-4 rounded-xl border border-zinc-200 bg-white p-5">
      <header className="flex items-center justify-between">
        <h2 className="text-base font-semibold text-zinc-800">通话记录</h2>
        <GhostButton onClick={load} disabled={loading}>
          {loading ? <Spinner /> : null}
          刷新
        </GhostButton>
      </header>

      {error ? <Banner tone="error" text={error} /> : null}

      {loading && records === null ? (
        <p className="flex items-center gap-2 text-sm text-zinc-500">
          <Spinner /> 加载中…
        </p>
      ) : null}

      {!loading && records && records.length === 0 && !error ? (
        <EmptyState title="暂无通话记录" hint="服务端返回空列表；发起一通通话后会出现在这里。" />
      ) : null}

      {records && records.length > 0 ? (
        <ul className="divide-y divide-zinc-100">
          {records.map((r) => (
            <li key={r.call_id} className="flex items-center justify-between py-2.5 text-sm">
              <div className="min-w-0">
                <p className="truncate font-medium text-zinc-800">
                  {r.caller ?? "?"} → {r.callee ?? "?"}
                  {r.video ? "（视频）" : ""}
                </p>
                <p className="truncate text-xs text-zinc-500">
                  {r.call_id}
                  {r.answer_device ? ` · 接听设备 ${r.answer_device}` : ""}
                </p>
              </div>
              <div className="ml-4 shrink-0 text-right text-xs text-zinc-500">
                <p>{r.ended_at_ms ? formatTime(r.ended_at_ms) : "—"}</p>
                <p className="text-zinc-600">{r.reason ?? "unknown"}</p>
              </div>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
