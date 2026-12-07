import { useState } from "react";
import {
  Archive,
  ArchiveRestore,
  BellOff,
  Bell,
  Check,
  MailOpen,
  Pin,
  PinOff,
  RotateCcw,
  Trash2,
} from "lucide-react";
import { ACTIONS, type DomainError } from "../../shell/core-contract";
import type { Conversation } from "../../shell/models";
import { useCoreAction, useToast } from "../../shell/store";
import { CHAT_ACTIONS, errorText, isNotImplementedError } from "./actions";

/** 列表行上可能由桥叠加的本机会话状态（shell Conversation 类型不含这些字段，故本地扩展）。 */
export type SessionConversation = Conversation & {
  archived?: boolean;
  manual_unread?: boolean;
  local_delete?: { status?: string; recover_until_ms?: number } | null;
};

/**
 * 会话行操作菜单：置顶/免打扰（沿用已登记 ACTIONS，保持既有测试 id）、
 * 归档/标记未读/本地删除（7 天可恢复）/恢复（G03 新 action，走本 feature actions.ts）。
 *
 * 诚实口径：
 * * 只在 dispatch 返回 ok 后才 toast 成功并触发列表重取；失败时菜单保持打开，
 *   错误由核心错误策略统一提示，绝不前端先删/先改再回滚（无假乐观）。
 * * 全端删除（服务端语义）桥当前回 NOT_IMPLEMENTED，菜单不提供伪装入口；
 *   本地删除与服务端删除是两条命令。
 */
export function SessionRowMenu({
  conv,
  onClose,
  onChanged,
}: {
  conv: SessionConversation;
  onClose: () => void;
  onChanged: () => void;
}) {
  const dispatch = useCoreAction();
  const toast = useToast();
  const [pending, setPending] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [inlineError, setInlineError] = useState<string | null>(null);

  const run = async (action: string, params: Record<string, unknown>, successLabel: string) => {
    if (pending) return;
    setPending(true);
    setInlineError(null);
    const response = await dispatch(action, params, {
      idempotencyKey: `${action}:${conv.conv_id}:${JSON.stringify(params)}`,
    });
    setPending(false);
    if (response.ok) {
      toast(successLabel);
      onChanged();
      onClose();
      return;
    }
    // 失败：不关闭菜单、不做本地乐观变更；NOT_IMPLEMENTED 给明确"未接入"文案。
    const message = isNotImplementedError(response.error)
      ? "该能力尚未在桌面桥接入（NOT_IMPLEMENTED），未执行任何本地变更。"
      : errorText(response.error as DomainError, "操作失败，请稍后重试。");
    setInlineError(message);
  };

  const deletedInWindow = conv.local_delete?.status === "deleted";

  return (
    <>
      <div className="fixed inset-0 z-20" onClick={onClose} />
      <div className="absolute right-2 top-11 z-30 w-[176px] overflow-hidden rounded-lg border border-[var(--line-strong)] bg-[var(--surface-2)] py-1 shadow-[var(--shadow-pop)]">
        <MenuItem
          testid="row-menu-pin"
          disabled={pending}
          icon={conv.pinned ? <PinOff size={12} /> : <Pin size={12} />}
          label={conv.pinned ? "取消置顶" : "置顶会话"}
          onClick={() =>
            void run(ACTIONS.conversationPin, { conv_id: conv.conv_id, value: !conv.pinned }, conv.pinned ? "已取消置顶" : "已置顶")
          }
        />
        <MenuItem
          testid="row-menu-mute"
          disabled={pending}
          icon={conv.muted ? <Bell size={12} /> : <BellOff size={12} />}
          label={conv.muted ? "恢复提醒" : "消息免打扰"}
          onClick={() =>
            void run(ACTIONS.conversationMute, { conv_id: conv.conv_id, value: !conv.muted }, conv.muted ? "已恢复提醒" : "已设为免打扰")
          }
        />
        <MenuItem
          testid="row-menu-archive"
          disabled={pending}
          icon={conv.archived ? <ArchiveRestore size={12} /> : <Archive size={12} />}
          label={conv.archived ? "取消归档" : "归档会话"}
          onClick={() =>
            void run(
              CHAT_ACTIONS.sessionArchive,
              { conv_id: conv.conv_id, value: !conv.archived },
              conv.archived ? "已取消归档" : "已归档（可在归档筛选中查看）",
            )
          }
        />
        <MenuItem
          testid="row-menu-unread"
          disabled={pending}
          icon={<MailOpen size={12} />}
          label="标记为未读"
          onClick={() => void run(CHAT_ACTIONS.sessionMarkUnread, { conv_id: conv.conv_id }, "已标记为未读")}
        />
        <MenuItem
          testid="row-menu-read"
          disabled={pending || conv.unread === 0}
          icon={<Check size={12} />}
          label="标为已读"
          onClick={() => void run(ACTIONS.messageRead, { conv_id: conv.conv_id }, "已标为已读")}
        />

        {deletedInWindow ? (
          <MenuItem
            testid="row-menu-restore"
            disabled={pending}
            icon={<RotateCcw size={12} />}
            label="恢复会话（7 天内）"
            onClick={() => void run(CHAT_ACTIONS.sessionRestore, { conv_id: conv.conv_id }, "会话已恢复")}
          />
        ) : (
          <MenuItem
            testid="row-menu-delete"
            disabled={pending}
            danger
            icon={<Trash2 size={12} />}
            label="删除会话（本地，可恢复）"
            onClick={() => setConfirmDelete(true)}
          />
        )}

        {confirmDelete ? (
          <div className="border-t border-[var(--line)] px-3 py-2">
            <p className="text-[9.5px] leading-relaxed text-[var(--ink-2)]">
              仅删除本机列表显示，消息仍在服务端；7 天内可在回收站恢复。确认删除？
            </p>
            <div className="mt-1.5 flex justify-end gap-1.5">
              <button
                type="button"
                className="rounded px-2 py-1 text-[9.5px] text-[var(--muted)] hover:bg-[var(--surface-3)]"
                onClick={() => setConfirmDelete(false)}
              >
                取消
              </button>
              <button
                type="button"
                disabled={pending}
                className="rounded bg-[var(--danger)] px-2 py-1 text-[9.5px] font-medium text-white disabled:opacity-50"
                data-testid="row-menu-delete-confirm"
                onClick={() =>
                  void run(CHAT_ACTIONS.sessionDeleteLocal, { conv_id: conv.conv_id }, "已删除，7 天内可恢复")
                }
              >
                确认删除
              </button>
            </div>
          </div>
        ) : null}

        {inlineError ? (
          <p className="border-t border-[var(--line)] px-3 py-1.5 text-[9px] leading-relaxed text-[var(--danger)]" data-testid="row-menu-error">
            {inlineError}
          </p>
        ) : null}
      </div>
    </>
  );
}

function MenuItem({
  icon,
  label,
  onClick,
  disabled,
  danger,
  testid,
}: {
  icon: React.ReactNode;
  label: string;
  onClick: () => void;
  disabled?: boolean;
  danger?: boolean;
  testid?: string;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      data-testid={testid}
      className={`flex w-full items-center gap-2 px-3 py-1.5 text-[10.5px] hover:bg-[var(--surface-3)] disabled:opacity-40 ${
        danger ? "text-[var(--danger)]" : "text-[var(--ink-2)]"
      }`}
    >
      {icon}
      {label}
    </button>
  );
}
