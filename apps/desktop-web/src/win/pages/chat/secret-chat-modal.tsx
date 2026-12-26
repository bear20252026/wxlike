import { useEffect, useState } from "react";
import { Btn, Modal, useToast } from "../../ui";
import { getSecretClient, type SecretSessionStatus } from "../../service";
import { serviceErrorCode } from "../../shell/conversation-actions";

const TTL_OPTIONS = [
  { ms: 30_000, label: "30 秒" },
  { ms: 60_000, label: "1 分钟" },
  { ms: 300_000, label: "5 分钟" },
  { ms: 3_600_000, label: "1 小时" },
] as const;

function describeError(e: unknown): string {
  if (e && typeof e === "object" && "message" in e && typeof (e as { message?: unknown }).message === "string") {
    return (e as { message: string }).message;
  }
  return String(e);
}

/**
 * 真实态秘密聊天面板：开关走 `secret.session.enable/disable`（本机 Olm 身份发布 +
 * 服务端 `/api/secret/{conv}`），状态来自 `secret.session.status`，并展示真实策略。
 * 不承诺截图拦截已由原生层强制（策略字段如实标注 enforcement）。
 */
export function SecretChatModal({
  open,
  onClose,
  chatId,
  enabled,
  onChanged,
}: {
  open: boolean;
  onClose: () => void;
  chatId: string;
  enabled: boolean;
  onChanged: (enabled: boolean) => void;
}) {
  const toast = useToast();
  const [status, setStatus] = useState<SecretSessionStatus | null>(null);
  const [ttlMs, setTtlMs] = useState<number>(60_000);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [fingerprint, setFingerprint] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    setLoading(true);
    setError(null);
    getSecretClient()
      .status(chatId)
      .then((s) => {
        if (cancelled) return;
        setStatus(s);
        if (s.ttlMs >= 1_000) setTtlMs(s.ttlMs);
        onChanged(s.enabled);
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(describeError(e));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [open, chatId, reloadKey, onChanged]);

  const doEnable = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const next = await getSecretClient().enable(chatId, ttlMs);
      setStatus(next);
      onChanged(next.enabled);
      toast(next.enabled ? "秘密聊天已启用（端到端加密）" : "服务端未启用秘密聊天");
    } catch (e) {
      setError(describeError(e));
      toast(`启用失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusy(false);
    }
  };

  const doDisable = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await getSecretClient().disable(chatId);
      onChanged(false);
      setStatus((prev) => (prev ? { ...prev, enabled: false, ttlMs: 0, source: "server" } : prev));
      toast("秘密聊天已关闭");
    } catch (e) {
      setError(describeError(e));
      toast(`关闭失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusy(false);
    }
  };

  const doAgree = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const res = await getSecretClient().agree(chatId);
      setFingerprint(res.fingerprint);
      toast("本机加密身份已发布");
    } catch (e) {
      setError(describeError(e));
      toast(`身份发布失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusy(false);
    }
  };

  const doExitClear = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const res = await getSecretClient().exitClear();
      toast(`已清除阅后即焚计时（${res.burns} 条）`);
    } catch (e) {
      setError(describeError(e));
      toast(`清除失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal open={open} onClose={onClose} title="秘密聊天" width={420}>
      <div style={{ display: "flex", flexDirection: "column", gap: 12, fontSize: 13 }}>
        <div style={{ color: "var(--wx-text-secondary)" }}>
          当前状态：<strong>{enabled ? "已启用" : "未启用"}</strong>
          {loading ? "（读取中…）" : status ? ` · 来源 ${status.source}` : ""}
        </div>
        <div style={{ color: "var(--wx-text-tertiary)", lineHeight: 1.5 }}>
          秘密文本消息使用本机 Curve25519 身份与对端预密钥包加密后发送；加密或建链失败会取消发送，绝不回退明文。
          图片、文件、转发等非文本消息当前在秘密会话中会被拒绝。
        </div>

        {status?.reason ? (
          <div style={{ color: "var(--wx-warning)", fontSize: 12 }}>
            服务端状态不可用：{status.reason}
          </div>
        ) : null}
        {status ? (
          <div style={{ fontSize: 12, color: "var(--wx-text-tertiary)", lineHeight: 1.6 }}>
            <div>密钥协商：{status.agreement} · 本机身份：{status.identityReady ? "已就绪" : "未初始化"}</div>
            <div>
              策略：转发禁止 {status.policy.forwardDisabled ? "是" : "否"} · 复制禁止 {status.policy.copyDisabled ? "是" : "否"} · 阅后即焚{" "}
              {status.policy.burnAfterRead ? "支持" : "不支持"} · 退出清空 {status.policy.exitClear ? "是" : "否"}
            </div>
            <div>强制范围：{status.policy.enforcement}</div>
          </div>
        ) : null}

        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <span>消失消息 TTL：</span>
          {TTL_OPTIONS.map((opt) => (
            <button
              key={opt.ms}
              type="button"
              className={"wx-btn wx-btn--sm" + (ttlMs === opt.ms ? " wx-btn--primary" : "")}
              disabled={busy}
              onClick={() => setTtlMs(opt.ms)}
            >
              {opt.label}
            </button>
          ))}
        </div>

        {fingerprint ? (
          <div style={{ fontSize: 12, wordBreak: "break-all", color: "var(--wx-text-secondary)" }}>
            本机身份指纹：{fingerprint}
          </div>
        ) : null}
        {error ? <div style={{ color: "var(--wx-danger)", fontSize: 12, wordBreak: "break-word" }}>{error}</div> : null}

        <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
          {enabled ? (
            <Btn variant="danger" disabled={busy} onClick={() => void doDisable()}>
              关闭秘密聊天
            </Btn>
          ) : (
            <Btn variant="primary" disabled={busy} onClick={() => void doEnable()}>
              启用秘密聊天
            </Btn>
          )}
          <Btn disabled={busy} onClick={() => void doAgree()}>
            发布加密身份
          </Btn>
          <Btn variant="ghost" disabled={busy} onClick={() => void doExitClear()}>
            退出即清
          </Btn>
          <Btn variant="ghost" disabled={busy || loading} onClick={() => setReloadKey((k) => k + 1)}>
            刷新状态
          </Btn>
        </div>
      </div>
    </Modal>
  );
}
