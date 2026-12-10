/**
 * 消息转发目标选择器（真实态）。
 *
 * 最小可用闭环：
 *  - 打开时确保会话列表已加载（`conversation.list` → `messaging.conversations.list`）；
 *  - 可搜索、多选目标会话（排除来源会话自身）；
 *  - 确认后调 `svc.message.forward(fromConvId, msgIds, targetConvIds)`
 *    （真实 action `messaging.forward`，service 生成确定性幂等键）；
 *  - 成功 toast 并关闭；失败保留弹窗与已选目标、toast 真实错误，绝不假成功关闭。
 *
 * 转发是纯写动作（service 无乐观本地态），失败时没有需要回滚的 UI 快照，
 * “回滚”体现为不关闭、不清选择、busy 复位，用户可直接重试。
 */
import { useEffect, useMemo, useState } from "react";
import { Avatar, Btn, EmptyState, Modal, Search, useToast } from "../../ui";
import { Icon } from "../../icons";
import { useConversation, useDesktopAppService } from "../../service";
import { describeError } from "./media-api";

export interface ForwardPickerModalProps {
  open: boolean;
  onClose: () => void;
  fromConvId: string;
  msgIds: string[];
}

export function ForwardPickerModal({ open, onClose, fromConvId, msgIds }: ForwardPickerModalProps) {
  const svc = useDesktopAppService();
  const convState = useConversation();
  const toast = useToast();
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  // 每次打开重置本地选择/搜索，并确保目标会话列表已拉取。
  useEffect(() => {
    if (!open) return;
    setQuery("");
    setSelected([]);
    setBusy(false);
    void svc.conversation.list().catch(() => {
      // 错误写入 conv.error，列表区由会话列表错误态/空态呈现，这里不吞成空列表。
    });
  }, [open, svc]);

  const targets = useMemo(() => {
    const q = query.trim().toLowerCase();
    return convState.items.filter(
      (c) => c.conv_id !== fromConvId && (!q || c.title.toLowerCase().includes(q)),
    );
  }, [convState.items, query, fromConvId]);

  const toggle = (convId: string) => {
    setSelected((prev) =>
      prev.includes(convId) ? prev.filter((id) => id !== convId) : [...prev, convId],
    );
  };

  const confirm = async () => {
    if (busy || selected.length === 0 || msgIds.length === 0) return;
    setBusy(true);
    try {
      const created = await svc.message.forward(fromConvId, msgIds, selected);
      toast(`已转发到 ${selected.length} 个会话（${created} 条消息）`);
      onClose();
    } catch (e) {
      // 失败不关闭、不清选择：service 无乐观写，保留选择供用户修正后重试。
      toast(`转发失败：${describeError(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="转发到会话"
      width={380}
      footer={
        <>
          <Btn onClick={onClose} disabled={busy}>
            取消
          </Btn>
          <Btn
            variant="primary"
            disabled={selected.length === 0 || busy || msgIds.length === 0}
            onClick={() => void confirm()}
          >
            {busy ? "转发中…" : selected.length > 0 ? `转发（${selected.length}）` : "转发"}
          </Btn>
        </>
      }
    >
      <Search placeholder="搜索会话" value={query} onChange={setQuery} />
      <div
        role="listbox"
        aria-label="选择转发目标会话"
        style={{ marginTop: 10, maxHeight: 320, overflowY: "auto", display: "flex", flexDirection: "column", gap: 4 }}
      >
        {targets.length === 0 ? (
          <EmptyState icon="chat" text={query.trim() ? "没有匹配的会话" : "暂无可转发的会话"} />
        ) : (
          targets.map((c) => {
            const active = selected.includes(c.conv_id);
            return (
              <button
                key={c.conv_id}
                type="button"
                role="option"
                aria-selected={active}
                data-testid={`wx-forward-target-${c.conv_id}`}
                onClick={() => toggle(c.conv_id)}
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 10,
                  width: "100%",
                  padding: "6px 8px",
                  border: 0,
                  borderRadius: 6,
                  background: active ? "var(--wx-bg-input)" : "transparent",
                  cursor: "pointer",
                  textAlign: "left",
                }}
              >
                <Avatar name={c.title} size={36} radius={4} />
                <span
                  style={{
                    flex: 1,
                    minWidth: 0,
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                    fontSize: 13,
                    color: "var(--wx-text-primary)",
                  }}
                >
                  {c.title}
                </span>
                {active && <Icon name="check" size={16} />}
              </button>
            );
          })
        )}
      </div>
      {selected.length > 0 && (
        <div className="wx-tiny" style={{ marginTop: 8, color: "var(--wx-text-secondary)" }}>
          已选 {selected.length} 个会话
        </div>
      )}
    </Modal>
  );
}
