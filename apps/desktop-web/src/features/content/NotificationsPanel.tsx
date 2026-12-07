/**
 * G05-05 通知收件箱（站内，事务内写入、dedupe 去重）。
 *
 * 只经 features/content/actions.ts 调 notification.* 动作面。
 * - 已读推进是服务端列（read_at），跨端共享；up_to_seq 含该序号，或 ids≤200；
 * - 真实系统推送通道缺失时服务端只落站内收件箱（push adapter NOT_IMPLEMENTED），
 *   本页不伪造推送送达。
 *
 * W1 待注册：挂到 shell 路由并把 notification.* 登记进 ACTIONS。
 */

import { useCallback, useEffect, useState } from "react";
import { CONTENT_ACTIONS, contentCall, contentErrorText, type NotificationItem } from "./actions";
import { Banner, EmptyState, GhostButton, PrimaryButton, Spinner, formatTime } from "./ui";

interface NotificationPage {
  items: NotificationItem[];
  unread_count?: number;
  next_cursor?: number | null;
}

export function NotificationsPanel() {
  const [items, setItems] = useState<NotificationItem[]>([]);
  const [unread, setUnread] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const data = await contentCall<NotificationPage>(CONTENT_ACTIONS.notificationList, { limit: 30 });
      setItems(data.items);
      setUnread(data.unread_count ?? data.items.filter((i) => i.read_at == null).length);
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const markAll = async () => {
    const maxSeq = items.reduce((m, i) => Math.max(m, i.seq), 0);
    if (maxSeq === 0) return;
    setBusy(true);
    setError(null);
    try {
      await contentCall(CONTENT_ACTIONS.notificationRead, { up_to_seq: maxSeq });
      await load();
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const markOne = async (id: string) => {
    setBusy(true);
    try {
      await contentCall(CONTENT_ACTIONS.notificationRead, { ids: [id] });
      await load();
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mx-auto max-w-2xl space-y-4 p-4">
      <header className="flex items-center justify-between">
        <div>
          <h1 className="text-lg font-semibold text-zinc-800">通知</h1>
          <p className="text-xs text-zinc-500">站内收件箱 · 未读 {unread} · 系统推送通道未接入时仅站内可见</p>
        </div>
        <PrimaryButton busy={busy} onClick={() => void markAll()}>全部已读</PrimaryButton>
      </header>

      {error ? <Banner tone="error" text={error} /> : null}

      {loading ? (
        <div className="flex justify-center py-10"><Spinner /></div>
      ) : items.length === 0 ? (
        <EmptyState title="暂无通知" />
      ) : (
        <ul className="space-y-2">
          {items.map((n) => (
            <li
              key={n.id}
              className={`flex items-start justify-between gap-3 rounded-xl border p-3 ${
                n.read_at == null ? "border-emerald-200 bg-emerald-50/40" : "border-zinc-200 bg-white"
              }`}
            >
              <div className="min-w-0">
                <p className="text-sm text-zinc-800">
                  <span className="mr-2 rounded bg-zinc-100 px-1.5 py-0.5 text-[10px] text-zinc-500">{n.kind}</span>
                  {n.text || `${n.target_kind ?? ""} ${n.target_id ?? ""}`}
                </p>
                <p className="mt-0.5 text-xs text-zinc-400">{n.created_at ? formatTime(n.created_at) : ""}</p>
              </div>
              {n.read_at == null ? (
                <GhostButton onClick={() => void markOne(n.id)}>标为已读</GhostButton>
              ) : null}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
