import { useState, type ReactNode } from "react";
import { api, ApiError } from "../api/client";
import { Button, ErrorBox, JsonView, Notice } from "./ui";

// 危险动作两阶段确认（对应后端 dry_run 预览 → 一次性 confirm 令牌执行）。
// 第一发不带 confirm：后端只回预览（含一次性令牌、对象元数据投影）；
// 第二发带 confirm：令牌单次有效、指纹绑定对象/动作/理由，重放/换对象/过期都会被拒。
// 组件不内置任何业务字段，body 由页面通过 buildBody 构造，避免臆造参数。

interface TwoStageProps {
  path: string;
  buildBody: (confirm?: string) => Record<string, unknown>;
  buttonLabel?: string;
  confirmLabel?: string;
  disabled?: boolean;
  onSettled?: (data: unknown) => void;
  renderPreview?: (preview: Record<string, unknown>) => ReactNode;
  hint?: string;
}

export function TwoStage({
  path,
  buildBody,
  buttonLabel = "生成预览",
  confirmLabel = "确认执行",
  disabled,
  onSettled,
  renderPreview,
  hint,
}: TwoStageProps) {
  const [phase, setPhase] = useState<"idle" | "preview" | "done">("idle");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);
  const [preview, setPreview] = useState<Record<string, unknown> | null>(null);
  const [result, setResult] = useState<unknown>(null);
  const [token, setToken] = useState<string | null>(null);

  async function previewCall() {
    setBusy(true);
    setError(null);
    setResult(null);
    try {
      const data = await api.post<{ result?: Record<string, unknown> }>(path, buildBody());
      const p = (data.result ?? data) as Record<string, unknown>;
      const confirmation = p.confirmation as { token?: string } | undefined;
      if (!confirmation?.token) {
        // 后端若直接执行（无预览阶段），也如实展示结果。
        setResult(data);
        setPhase("done");
        onSettled?.(data);
        return;
      }
      setPreview(p);
      setToken(confirmation.token);
      setPhase("preview");
    } catch (e) {
      setError(e instanceof ApiError ? e : new ApiError(0, String(e)));
    } finally {
      setBusy(false);
    }
  }

  async function confirmCall() {
    if (!token) return;
    setBusy(true);
    setError(null);
    try {
      const data = await api.post(path, buildBody(token));
      setResult(data);
      setPhase("done");
      setToken(null);
      onSettled?.(data);
    } catch (e) {
      setError(e instanceof ApiError ? e : new ApiError(0, String(e)));
    } finally {
      setBusy(false);
    }
  }

  function reset() {
    setPhase("idle");
    setPreview(null);
    setResult(null);
    setToken(null);
    setError(null);
  }

  return (
    <div className="two-stage">
      {hint && <Notice tone="warn">{hint}</Notice>}
      <div className="row-actions">
        {phase === "idle" && (
          <Button variant="danger" disabled={disabled || busy} onClick={previewCall}>
            {busy ? "请求中…" : buttonLabel}
          </Button>
        )}
        {phase === "preview" && (
          <>
            <Button variant="danger" disabled={busy} onClick={confirmCall}>
              {busy ? "执行中…" : confirmLabel}
            </Button>
            <Button disabled={busy} onClick={reset}>取消</Button>
          </>
        )}
        {phase === "done" && (
          <Button disabled={busy} onClick={reset}>再次操作</Button>
        )}
      </div>

      {error && <ErrorBox error={error} />}

      {phase === "preview" && preview && (
        <div className="preview-box">
          <div className="preview-title">执行预览（确认令牌 5 分钟内单次有效）</div>
          {renderPreview ? renderPreview(preview) : <JsonView value={preview} />}
        </div>
      )}

      {phase === "done" && result !== null && (
        <div className="preview-box">
          <div className="preview-title">执行回执</div>
          <JsonView value={result} />
        </div>
      )}
    </div>
  );
}
