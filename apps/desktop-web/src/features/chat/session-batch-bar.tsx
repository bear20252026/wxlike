import { useState } from "react";
import { Archive, BellOff, CheckCheck, Pin, Trash2, X } from "lucide-react";
import { useCoreAction, useToast } from "../../shell/store";
import { CHAT_ACTIONS, type SessionBatchData, type SessionBatchOp } from "./actions";

/**
 * 会话列表批量操作条：逐条 op 交给桥 `messaging.session.batch`，
 * 桥返回每条结果（部分失败不伪装整批成功）；前端按 succeeded/failed 如实提示。
 */
export function SessionBatchBar({
  selected,
  onClear,
  onChanged,
}: {
  selected: Set<string>;
  onClear: () => void;
  onChanged: () => void;
}) {
  const dispatch = useCoreAction();
  const toast = useToast();
  const [pendingAction, setPendingAction] = useState<string | null>(null);
  const [lastResult, setLastResult] = useState<SessionBatchData | null>(null);

  const run = async (action: SessionBatchOp["action"], value?: boolean) => {
    if (pendingAction || selected.size === 0) return;
    setPendingAction(action);
    setLastResult(null);
    const ops: SessionBatchOp[] = [...selected].map((conv_id) => ({ action, conv_id, value }));
    const response = await dispatch<SessionBatchData>(CHAT_ACTIONS.sessionBatch, { ops }, {
      idempotencyKey: `batch:${action}:${[...selected].sort().join(",")}`,
    });
    setPendingAction(null);
    if (response.ok) {
      setLastResult(response.data);
      if (response.data.failed === 0) {
        toast(`批量操作完成：${response.data.succeeded} 个会话`);
        onChanged();
        onClear();
      } else {
        toast(`完成 ${response.data.succeeded} 个，失败 ${response.data.failed} 个`, "error");
        onChanged();
      }
    } else {
      toast("批量操作失败，未执行变更", "error");
    }
  };

  const buttons: { action: SessionBatchOp["action"]; label: string; icon: React.ReactNode; value?: boolean; danger?: boolean }[] = [
    { action: "pin", label: "置顶", icon: <Pin size={12} />, value: true },
    { action: "mute", label: "免打扰", icon: <BellOff size={12} />, value: true },
    { action: "archive", label: "归档", icon: <Archive size={12} />, value: true },
    { action: "mark_read", label: "标已读", icon: <CheckCheck size={12} /> },
    { action: "delete_local", label: "删除", icon: <Trash2 size={12} />, danger: true },
  ];

  return (
    <div className="shrink-0 border-t border-[var(--line)] bg-[var(--surface-2)] px-2.5 py-2" data-testid="session-batch-bar">
      <div className="flex items-center gap-1">
        <span className="mr-1 text-[10px] font-medium text-[var(--ink-2)]">已选 {selected.size}</span>
        {buttons.map((b) => (
          <button
            key={b.action}
            type="button"
            disabled={pendingAction !== null}
            onClick={() => void run(b.action, b.value)}
            data-testid={`batch-${b.action}`}
            className={`flex items-center gap-1 rounded px-2 py-1 text-[9.5px] hover:bg-[var(--surface-3)] disabled:opacity-40 ${
              b.danger ? "text-[var(--danger)]" : "text-[var(--ink-2)]"
            }`}
          >
            {b.icon}
            {b.label}
          </button>
        ))}
        <button
          type="button"
          onClick={onClear}
          className="ml-auto grid h-6 w-6 place-items-center rounded text-[var(--muted)] hover:bg-[var(--surface-3)]"
          aria-label="退出批量选择"
          data-testid="batch-exit"
        >
          <X size={13} />
        </button>
      </div>
      {lastResult && lastResult.failed > 0 ? (
        <ul className="mt-1 max-h-16 overflow-y-auto text-[9px] text-[var(--danger)]">
          {lastResult.results
            .filter((r) => !r.ok)
            .map((r) => (
              <li key={`${r.conv_id}-${r.action}`}>
                {r.conv_id}：{r.error ?? "失败"}
              </li>
            ))}
        </ul>
      ) : null}
    </div>
  );
}
