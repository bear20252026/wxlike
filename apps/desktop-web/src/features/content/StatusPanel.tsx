/**
 * G05-06 我的状态 / 好友状态 / 背景 / 到期。
 *
 * 只经 features/content/actions.ts 调 status.* 动作面。
 * - 到期由服务端时钟判定（expires_at = 服务端 now + 24h），前端不决定过期；
 * - 受众 friends/public/private 读时裁决，拉黑双向失效；
 * - 背景图先存草稿（本人图片闸），发布状态时引用；
 * - 反应唯一、幂等切换；清除仅作者本人。
 *
 * W1 待注册：挂到 shell 路由并把 status.* 登记进 ACTIONS。
 */

import { useCallback, useEffect, useState } from "react";
import { CONTENT_ACTIONS, contentCall, contentErrorText, type StatusItem } from "./actions";
import { Banner, EmptyState, GhostButton, PrimaryButton, Spinner, formatTime } from "./ui";

type Scope = "friends" | "mine";

export function StatusPanel() {
  const [scope, setScope] = useState<Scope>("friends");
  const [items, setItems] = useState<StatusItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const load = useCallback(async (nextScope: Scope) => {
    setLoading(true);
    setError(null);
    try {
      const data = await contentCall<{ items: StatusItem[] }>(CONTENT_ACTIONS.statusList, { scope: nextScope });
      setItems(data.items);
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load(scope);
  }, [scope, load]);

  const react = async (id: string) => {
    setBusy(`react-${id}`);
    try {
      await contentCall(CONTENT_ACTIONS.statusReact, { status_id: id });
      await load(scope);
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setBusy(null);
    }
  };

  const clear = async (id: string) => {
    setBusy(`clear-${id}`);
    try {
      await contentCall(CONTENT_ACTIONS.statusClear, { status_id: id });
      await load(scope);
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="mx-auto max-w-2xl space-y-4 p-4">
      <header>
        <h1 className="text-lg font-semibold text-zinc-800">状态</h1>
        <p className="text-xs text-zinc-500">好友状态 · 24 小时自动失效（服务端时钟）· 受众读时裁决</p>
      </header>

      <div className="flex gap-2">
        {(["friends", "mine"] as Scope[]).map((s) => (
          <button
            key={s}
            type="button"
            onClick={() => setScope(s)}
            className={`rounded-full border px-3 py-1 text-sm ${
              scope === s ? "border-emerald-600 bg-emerald-50 text-emerald-700" : "border-zinc-200 text-zinc-600 hover:bg-zinc-50"
            }`}
          >
            {s === "friends" ? "好友状态" : "我的状态"}
          </button>
        ))}
      </div>

      {error ? <Banner tone="error" text={error} /> : null}

      {loading ? (
        <div className="flex justify-center py-10"><Spinner /></div>
      ) : items.length === 0 ? (
        <EmptyState title={scope === "mine" ? "你还没有生效中的状态" : "暂无好友状态"} hint="发布一条状态，或等待好友更新" />
      ) : (
        <ul className="space-y-3">
          {items.map((s) => (
            <li key={s.id} className="rounded-xl border border-zinc-200 bg-white p-3">
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0">
                  <p className="text-sm font-medium text-zinc-800">
                    {scope === "mine" ? "我" : s.owner_id}
                    <span className="ml-2 rounded bg-zinc-100 px-1.5 py-0.5 text-[10px] text-zinc-500">{s.audience}</span>
                  </p>
                  <p className="mt-1 whitespace-pre-wrap text-sm text-zinc-700">{s.text || "（图片/语音状态）"}</p>
                  <p className="mt-1 text-xs text-zinc-400">
                    {s.created_at ? formatTime(s.created_at) : ""} · 到期 {s.expires_at ? formatTime(s.expires_at) : "—"} · 反应 {s.reaction_count ?? 0}
                  </p>
                </div>
                {scope === "mine" ? (
                  <GhostButton tone="danger" disabled={busy === `clear-${s.id}`} onClick={() => void clear(s.id)}>
                    清除
                  </GhostButton>
                ) : null}
              </div>
              <div className="mt-2">
                <GhostButton disabled={busy === `react-${s.id}`} onClick={() => void react(s.id)}>
                  {s.my_reacted ? "取消反应" : "反应"}
                </GhostButton>
              </div>
            </li>
          ))}
        </ul>
      )}

      <StatusComposer onPublished={() => void load(scope)} />
    </div>
  );
}

function StatusComposer({ onPublished }: { onPublished: () => void }) {
  const [text, setText] = useState("");
  const [audience, setAudience] = useState<"friends" | "public" | "private">("friends");
  const [mediaId, setMediaId] = useState("");
  const [backgroundId, setBackgroundId] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async () => {
    if (!text.trim() && !mediaId.trim()) {
      setError("状态文案或媒体至少填一项");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await contentCall(CONTENT_ACTIONS.statusSet, {
        text: text.trim(),
        audience,
        media_id: mediaId.trim() || undefined,
        background_media_id: backgroundId.trim() || undefined,
      });
      setText("");
      setMediaId("");
      setBackgroundId("");
      onPublished();
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const saveBackground = async () => {
    if (!backgroundId.trim()) {
      setError("请先填写背景图 media_id（本人上传图片）");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await contentCall(CONTENT_ACTIONS.statusBackgroundSave, { media_id: backgroundId.trim() });
      setError(null);
    } catch (err) {
      setError(contentErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="rounded-xl border border-zinc-200 bg-white p-3">
      <h2 className="mb-2 text-sm font-semibold text-zinc-800">发布状态</h2>
      <textarea
        value={text}
        onChange={(e) => setText(e.target.value)}
        placeholder="此刻在做什么…（≤500 字）"
        rows={2}
        className="mb-2 w-full rounded-lg border border-zinc-200 px-3 py-1.5 text-sm"
      />
      <div className="mb-2 flex flex-wrap items-center gap-2">
        <label className="text-xs text-zinc-500">受众</label>
        <select
          value={audience}
          onChange={(e) => setAudience(e.target.value as typeof audience)}
          className="rounded-lg border border-zinc-200 px-2 py-1 text-sm"
        >
          <option value="friends">好友</option>
          <option value="public">公开</option>
          <option value="private">仅自己</option>
        </select>
        <input
          value={mediaId}
          onChange={(e) => setMediaId(e.target.value)}
          placeholder="状态媒体 media_id（可选）"
          className="min-w-0 flex-1 rounded-lg border border-zinc-200 px-2 py-1 text-sm"
        />
      </div>
      <div className="mb-2 flex flex-wrap items-center gap-2">
        <input
          value={backgroundId}
          onChange={(e) => setBackgroundId(e.target.value)}
          placeholder="背景图 media_id（可选，本人上传）"
          className="min-w-0 flex-1 rounded-lg border border-zinc-200 px-2 py-1 text-sm"
        />
        <GhostButton onClick={() => void saveBackground()}>存背景草稿</GhostButton>
      </div>
      {error ? <Banner tone="error" text={error} /> : null}
      <PrimaryButton busy={busy} onClick={() => void submit()}>发布状态</PrimaryButton>
    </section>
  );
}
