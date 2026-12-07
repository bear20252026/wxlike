import { useEffect, useRef, useState } from "react";
import { Shield, ShieldOff, Timer, Trash2 } from "lucide-react";
import { useCoreAction, useToast } from "../../shell/store";
import { Button, Dialog, IconButton } from "../../shell/ui";
import {
  CHAT_ACTIONS,
  errorText,
  isNotImplementedError,
  type SecretStatusData,
} from "./actions";

/**
 * 阅后即焚倒计时气泡（纯展示 + 本地计时）。
 * 到期后回调 onExpired（由父组件调 secret.message.tick 确认销毁）。
 * 注意：这只是本机内存计时器，不代表消息已被加密或服务端已销毁。
 */
export function SecretCountdownBubble({
  burnAtMs,
  onExpired,
  testid = "secret-countdown",
}: {
  burnAtMs: number;
  onExpired?: () => void;
  testid?: string;
}) {
  const [remaining, setRemaining] = useState(() => Math.max(0, burnAtMs - Date.now()));
  const expiredFired = useRef(false);

  useEffect(() => {
    const timer = window.setInterval(() => {
      const left = Math.max(0, burnAtMs - Date.now());
      setRemaining(left);
      if (left <= 0 && !expiredFired.current) {
        expiredFired.current = true;
        onExpired?.();
      }
    }, 250);
    return () => window.clearInterval(timer);
  }, [burnAtMs, onExpired]);

  const totalSeconds = Math.ceil(remaining / 1000);
  const mm = String(Math.floor(totalSeconds / 60)).padStart(2, "0");
  const ss = String(totalSeconds % 60).padStart(2, "0");
  const expired = remaining <= 0;

  return (
    <span
      className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[9.5px] font-medium ${
        expired ? "bg-[var(--surface-3)] text-[var(--muted)]" : "bg-[var(--danger)]/10 text-[var(--danger)]"
      }`}
      data-testid={testid}
    >
      <Timer size={10} />
      {expired ? "已到销毁时间" : `${mm}:${ss} 后销毁`}
    </span>
  );
}

const DEFAULT_POLICY: SecretStatusData["policy"] = {
  screenshot_blocked: true,
  forward_disabled: true,
  copy_disabled: true,
  exit_clear: true,
  burn_after_read: true,
  enforcement: "ui_only_until_native_channel",
};

/** 会话头部的秘密聊天入口按钮。 */
export function SecretChatButton({ convId, onClick }: { convId: string; onClick: () => void }) {
  return (
    <IconButton label={`秘密聊天 · ${convId}`} onClick={onClick} data-testid="chat-secret-entry" data-conv-id={convId}>
      <Shield size={15} />
    </IconButton>
  );
}

/**
 * 秘密聊天对话框。
 *
 * 诚实口径：真实 E2EE 会话密钥协商通道未接入，`secret.session.enable/agree`
 * 桥回 NOT_IMPLEMENTED，这里显示"尚未接入"而不是伪造启用成功。
 * 阅后即焚计时、策略标记、退出即清是真实可用的本机能力（内存态，不落盘）。
 */
export function SecretChatDialog({
  open,
  onClose,
  convId,
}: {
  open: boolean;
  onClose: () => void;
  convId: string;
}) {
  const dispatch = useCoreAction();
  const toast = useToast();
  const [status, setStatus] = useState<SecretStatusData | null>(null);
  const [loadingStatus, setLoadingStatus] = useState(false);
  const [enableError, setEnableError] = useState<string | null>(null);
  const [enabling, setEnabling] = useState(false);
  const [armed, setArmed] = useState<{ msg_id: string; burn_at_ms: number; ttl_ms: number } | null>(null);
  const [ttl, setTtl] = useState(30_000);
  const [busy, setBusy] = useState(false);

  const refreshStatus = async () => {
    setLoadingStatus(true);
    const response = await dispatch<SecretStatusData>(
      CHAT_ACTIONS.secretStatus,
      { conv_id: convId },
      { silent: true },
    );
    setLoadingStatus(false);
    if (response.ok) setStatus(response.data);
  };

  useEffect(() => {
    if (open && convId) {
      setEnableError(null);
      setArmed(null);
      void refreshStatus();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, convId]);

  const enable = async () => {
    setEnabling(true);
    setEnableError(null);
    const response = await dispatch(CHAT_ACTIONS.secretEnable, { conv_id: convId });
    setEnabling(false);
    if (response.ok) {
      toast("秘密聊天已启用");
      void refreshStatus();
    } else {
      // NOT_IMPLEMENTED：明确告知未接入，不做假启用。
      setEnableError(
        isNotImplementedError(response.error)
          ? "真实 E2EE 密钥协商通道尚未接入（NOT_IMPLEMENTED）：当前不能启用加密秘密聊天，也不会伪造加密成功。下方本机阅后即焚计时仍可试用。"
          : errorText(response.error, "启用失败，请稍后重试。"),
      );
    }
  };

  const armBurn = async () => {
    if (busy) return;
    setBusy(true);
    const msgId = `local-burn-${Date.now()}`;
    const response = await dispatch<{ burn_at_ms: number; ttl_ms: number; msg_id: string }>(
      CHAT_ACTIONS.secretMessageBurn,
      { conv_id: convId, msg_id: msgId, ttl_ms: ttl },
      { idempotencyKey: `burn:${convId}:${msgId}` },
    );
    setBusy(false);
    if (response.ok) {
      setArmed({ msg_id: response.data.msg_id, burn_at_ms: response.data.burn_at_ms, ttl_ms: response.data.ttl_ms });
      toast("已武装本机阅后即焚计时器（内存态，不加密、不落盘）");
    } else {
      toast(errorText(response.error, "武装计时失败"), "error");
    }
  };

  const onBurnExpired = async () => {
    await dispatch(CHAT_ACTIONS.secretMessageTick, { conv_id: convId });
    setArmed(null);
    toast("计时到期，本机秘密消息已销毁");
  };

  const exitClear = async () => {
    const response = await dispatch<{ cleared: boolean; burns: number }>(CHAT_ACTIONS.secretExitClear, {});
    if (response.ok) {
      setArmed(null);
      toast(`已退出并清空本机秘密状态（${response.data.burns} 个计时器）`);
    } else {
      toast(errorText(response.error, "清理失败"), "error");
    }
  };

  const policy = status?.policy ?? DEFAULT_POLICY;
  // 未接入时仍允许点击"尝试启用"，由桥返回 NOT_IMPLEMENTED 并在下方如实展示，
  // 而不是用 disabled 把真实失败藏起来。
  const unavailable = status?.agreement === "unavailable" || !status?.enabled;

  return (
    <Dialog open={open} title="秘密聊天" description="端到端加密协商未接入前，仅提供本机阅后即焚与策略标记。" onClose={onClose} width={440}>
      <div className="space-y-3">
        <div className="rounded-md border border-[var(--line)] bg-[var(--surface-3)]/50 px-3 py-2">
          <div className="flex items-center gap-2">
            <ShieldOff size={14} className={unavailable ? "text-[var(--muted)]" : "text-[var(--accent)]"} />
            <span className="text-[11px] font-medium text-[var(--ink)]">
              {loadingStatus ? "正在读取状态…" : status?.enabled ? "秘密会话已启用" : "加密协商未接入"}
            </span>
          </div>
          <p className="mt-1 text-[9.5px] leading-relaxed text-[var(--muted)]">
            {status?.reason ?? "桌面桥尚未接入真实 E2EE 会话密钥协商通道；不会伪造密钥或加密成功。"}
          </p>
          <div className="mt-2 flex gap-2">
            <Button size="sm" pending={enabling} onClick={() => void enable()} data-testid="secret-enable">
              <Shield size={12} /> 尝试启用秘密聊天
            </Button>
            <Button size="sm" variant="ghost" onClick={() => void exitClear()} data-testid="secret-exit-clear">
              <Trash2 size={12} /> 退出即清
            </Button>
          </div>
          {enableError ? (
            <p className="mt-2 rounded bg-[var(--danger)]/5 px-2 py-1.5 text-[9.5px] leading-relaxed text-[var(--danger)]" data-testid="secret-enable-error">
              {enableError}
            </p>
          ) : null}
        </div>

        <div>
          <p className="mb-1 text-[10px] font-medium text-[var(--ink-2)]">本机策略标记（UI 级，原生强制待平台接入）</p>
          <ul className="grid grid-cols-2 gap-1 text-[9.5px] text-[var(--muted)]">
            <li>截图禁用：{policy.screenshot_blocked ? "是（标记）" : "否"}</li>
            <li>转发禁用：{policy.forward_disabled ? "是（标记）" : "否"}</li>
            <li>复制禁用：{policy.copy_disabled ? "是（标记）" : "否"}</li>
            <li>退出即清：{policy.exit_clear ? "是" : "否"}</li>
            <li>阅后即焚：{policy.burn_after_read ? "是" : "否"}</li>
            <li>强制级别：{policy.enforcement}</li>
          </ul>
        </div>

        <div className="rounded-md border border-[var(--line)] px-3 py-2">
          <p className="mb-1.5 text-[10px] font-medium text-[var(--ink-2)]">阅后即焚计时（本机内存演示，不加密）</p>
          <div className="flex items-center gap-2">
            <select
              value={ttl}
              onChange={(e) => setTtl(Number(e.target.value))}
              className="h-7 rounded-md border border-[var(--line-strong)] bg-[var(--surface)] px-1.5 text-[10px] text-[var(--ink)]"
              aria-label="销毁时长"
              data-testid="secret-ttl-select"
            >
              <option value={10_000}>10 秒</option>
              <option value={30_000}>30 秒</option>
              <option value={60_000}>60 秒</option>
            </select>
            <Button size="sm" variant="ghost" pending={busy} onClick={() => void armBurn()} data-testid="secret-arm-burn">
              <Timer size={12} /> 武装计时
            </Button>
            {armed ? <SecretCountdownBubble burnAtMs={armed.burn_at_ms} onExpired={() => void onBurnExpired()} /> : null}
          </div>
          <p className="mt-1.5 text-[9px] leading-relaxed text-[var(--muted)]">
            计时器只保存在进程内存，密钥与明文都不写入消息库；退出应用即清空。
          </p>
        </div>
      </div>
    </Dialog>
  );
}
