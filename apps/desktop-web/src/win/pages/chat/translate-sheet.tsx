/**
 * 聊天消息翻译底部弹层（桌面 Tauri，第二轮：客户端直连腾讯混元）。
 *
 * 架构口径：
 * - 本组件**不直接发 HTTP、不接触 token**；只经 `core_dispatch` 的
 *   `translate.local.*` action（`ui/src-tauri/src/core_bridge/translate_local.inc`），
 *   Rust 侧复用 `wxlike-translation::DirectTranslationClient`（默认 local_direct）进程内直连混元。
 * - 错误码来自 Rust 稳定契约（TRANSLATION_NO_NETWORK / TIMEOUT / UPSTREAM_RATE_LIMITED /
 *   UPSTREAM_UNAVAILABLE / CONSENT_REQUIRED / CANCELLED 等），这里只做展示与重试，
 *   **绝不使用样例译文或空串冒充成功**。
 * - 纯浏览器预览（非 Tauri 宿主）优雅降级为“仅桌面客户端可用”，不伪造结果。
 *
 * 挂载方式（ChatScreen 消息操作区“翻译”动作）见 artifacts/agent-reports/translate-direct-report.md
 * 末尾“待挂载一行 diff”；本轮按任务书不修改 composer.tsx / ChatScreen。
 */
import { useCallback, useEffect, useState, type CSSProperties } from "react";
import { Btn } from "../../ui";
import { isHost } from "../../platform";
import { getWinBridgeApi } from "../../service";
import { ACTIONS } from "../../../shell/core-contract";

export interface TranslateSheetProps {
  open: boolean;
  /** 待翻译原文（消息文本）。 */
  text: string;
  /** 源语言；null/undefined 表示自动检测。 */
  source?: string | null;
  /** 目标语言，默认简体中文。 */
  target?: string;
  onClose: () => void;
}

interface TranslateResultDto {
  text: string;
  sourceLanguage: string;
  targetLanguage: string;
  confidence: number;
  provider: string;
  mode: string;
}

interface TranslateErrorDto {
  code?: string;
  /** ServiceError.rawCode：桥原样透传的 TRANSLATION_* 域码（code 可能被映射成 UNKNOWN）。 */
  rawCode?: string;
  message?: string;
}

type Phase = "idle" | "consent" | "loading" | "result" | "error";

const TARGET_OPTIONS = [
  { value: "zh-CN", label: "简体中文" },
  { value: "en-US", label: "English" },
  { value: "ja-JP", label: "日本語" },
  { value: "zh-TR", label: "繁體中文" },
];

/** 错误码 → 诚实的中文提示（Rust 已给静态 message，这里仅在缺省/兜底时补文案）。 */
function fallbackMessage(code: string): string {
  switch (code) {
    case "TRANSLATION_CONSENT_REQUIRED":
      return "请先同意翻译上传授权后再使用翻译。";
    case "TRANSLATION_RATE_LIMITED":
      return "操作过于频繁，请稍后再试（本地限流）。";
    case "TRANSLATION_UPSTREAM_RATE_LIMITED":
      return "翻译服务繁忙（上游限流），请稍后再试。";
    case "TRANSLATION_UPSTREAM_UNAVAILABLE":
      return "翻译服务暂时不可用，请稍后重试。";
    case "TRANSLATION_TIMEOUT":
      return "翻译请求超时，请检查网络后重试。";
    case "TRANSLATION_NO_NETWORK":
      return "当前无网络连接，翻译需要联网，暂不可用。";
    case "TRANSLATION_UNAUTHORIZED":
      return "翻译服务鉴权失败，请稍后重试。";
    case "TRANSLATION_DISABLED":
      return "翻译功能已关闭，可在设置中开启。";
    case "TRANSLATION_SERVER_PROXY_UNCONFIGURED":
      return "服务端代理模式未配置服务器地址。";
    case "TRANSLATION_CANCELLED":
      return "翻译已取消。";
    default:
      return "翻译失败，请稍后重试。";
  }
}

function readErrorCode(e: unknown): string {
  if (e && typeof e === "object") {
    const err = e as TranslateErrorDto;
    // 优先取桥原始域码（TRANSLATION_*）；ServiceError.code 对未知域码会归 UNKNOWN。
    if (typeof err.rawCode === "string" && err.rawCode) return err.rawCode;
    if (typeof err.code === "string" && err.code) return err.code;
  }
  return "";
}

function readErrorMessage(e: unknown, code: string): string {
  if (e && typeof e === "object" && "message" in e) {
    const msg = (e as TranslateErrorDto).message;
    if (msg && msg.trim()) return msg;
  }
  return fallbackMessage(code);
}

const overlayStyle: CSSProperties = {
  position: "fixed",
  inset: 0,
  background: "rgba(0,0,0,0.42)",
  display: "flex",
  alignItems: "flex-end",
  justifyContent: "center",
  zIndex: 1200,
};

const panelStyle: CSSProperties = {
  width: "min(560px, 100%)",
  maxHeight: "78vh",
  overflowY: "auto",
  background: "var(--wx-bg-elevated, #fff)",
  borderRadius: "18px 18px 0 0",
  padding: "18px 18px 22px",
  boxShadow: "0 -8px 32px rgba(0,0,0,0.18)",
  color: "var(--wx-text-primary, #1a1a1a)",
};

const rowStyle: CSSProperties = { display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" };

export function TranslateSheet({ open, text, source, target = "zh-CN", onClose }: TranslateSheetProps) {
  const [phase, setPhase] = useState<Phase>("idle");
  const [result, setResult] = useState<TranslateResultDto | null>(null);
  const [errorCode, setErrorCode] = useState<string>("");
  const [errorMessage, setErrorMessage] = useState<string>("");
  const [targetLang, setTargetLang] = useState<string>(target);
  const [consentGranted, setConsentGranted] = useState<boolean>(false);

  // 走 core_dispatch 的 translate.local.* action（单例 client，失败抛 ServiceError）。
  const core = getWinBridgeApi();

  // 每次打开：重置状态并探测 consent；已授权则自动发起翻译。
  useEffect(() => {
    if (!open) return;
    setPhase("idle");
    setResult(null);
    setErrorCode("");
    setErrorMessage("");
    setTargetLang(target);
    if (!isHost) {
      setErrorCode("WEB_UNSUPPORTED");
      setErrorMessage("翻译仅在桌面客户端内可用（Tauri Rust 直连）。");
      setPhase("error");
      return;
    }
    let alive = true;
    core
      .callAction<{ granted: boolean; expiresAtMs: number }>(ACTIONS.translateLocalConsentStatus)
      .then((status) => {
        if (!alive) return;
        setConsentGranted(Boolean(status.granted));
        if (status.granted) {
          void runTranslate();
        } else {
          setPhase("consent");
        }
      })
      .catch(() => {
        // 查不到状态时保守要求同意，绝不默认放行。
        if (alive) setPhase("consent");
      });
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, text]);

  const runTranslate = useCallback(async () => {
    if (!text.trim()) {
      setErrorCode("TRANSLATION_INVALID_ARGUMENT");
      setErrorMessage("没有可翻译的文本。");
      setPhase("error");
      return;
    }
    setPhase("loading");
    setResult(null);
    setErrorCode("");
    setErrorMessage("");
    try {
      const res = await core.callAction<TranslateResultDto>(ACTIONS.translateLocalText, {
        text,
        source: source ?? null,
        target: targetLang,
      });
      // 只有 Rust 返回 Ok 且译文非空才展示；空串由 Rust 侧拒绝，这里再兜底。
      if (!res || !res.text || !res.text.trim()) {
        setErrorCode("TRANSLATION_BAD_RESPONSE");
        setErrorMessage("翻译服务返回了空结果，未展示样例译文。");
        setPhase("error");
        return;
      }
      setResult(res);
      setPhase("result");
    } catch (e) {
      const code = readErrorCode(e);
      if (code === "TRANSLATION_CANCELLED" || code === "CANCELLED") {
        setPhase("idle");
        return;
      }
      setErrorCode(code);
      setErrorMessage(readErrorMessage(e, code));
      setPhase("error");
    }
  }, [text, source, targetLang, core]);

  const agreeAndTranslate = useCallback(async () => {
    try {
      await core.callAction(ACTIONS.translateLocalConsentGrant, { ttlMs: 10 * 60 * 1000 });
      setConsentGranted(true);
      await runTranslate();
    } catch (e) {
      const code = readErrorCode(e);
      setErrorCode(code);
      setErrorMessage(readErrorMessage(e, code));
      setPhase("error");
    }
  }, [runTranslate, core]);

  const cancelTranslate = useCallback(async () => {
    try {
      await core.callAction(ACTIONS.translateLocalCancel);
    } catch {
      /* 取消信号尽力而为；进行中的请求由 Rust 超时兜底 */
    }
    setPhase("idle");
  }, [core]);

  if (!open) return null;

  return (
    <div style={overlayStyle} role="dialog" aria-modal="true" aria-label="翻译" onClick={onClose}>
      <div style={panelStyle} onClick={(e) => e.stopPropagation()}>
        <div style={{ ...rowStyle, justifyContent: "space-between", marginBottom: 10 }}>
          <strong style={{ fontSize: 16 }}>翻译</strong>
          <Btn size="sm" onClick={onClose}>
            关闭
          </Btn>
        </div>

        <div
          style={{
            background: "var(--wx-bg-subtle, #f5f6f8)",
            borderRadius: 10,
            padding: "10px 12px",
            fontSize: 14,
            lineHeight: 1.55,
            whiteSpace: "pre-wrap",
            wordBreak: "break-word",
            maxHeight: 160,
            overflowY: "auto",
            marginBottom: 12,
          }}
        >
          {text}
        </div>

        {phase === "idle" && (
          <div style={rowStyle}>
            <select
              value={targetLang}
              onChange={(e) => setTargetLang(e.target.value)}
              style={{ padding: "6px 8px", borderRadius: 8, border: "1px solid var(--wx-border, #ddd)" }}
              aria-label="目标语言"
            >
              {TARGET_OPTIONS.map((o) => (
                <option key={o.value} value={o.value}>
                  {o.label}
                </option>
              ))}
            </select>
            <Btn size="sm" onClick={() => void runTranslate()}>
              开始翻译
            </Btn>
            {!consentGranted && <span style={{ fontSize: 12, opacity: 0.7 }}>首次使用需先同意授权</span>}
          </div>
        )}

        {phase === "consent" && (
          <div>
            <p style={{ fontSize: 13, lineHeight: 1.6, margin: "0 0 12px" }}>
              翻译将由客户端直接联网调用腾讯混元服务（不经过 WxLike 服务器转发原文）。
              请确认同意在本机发起翻译请求；授权有效期 10 分钟，可随时在设置中撤回。
            </p>
            <div style={rowStyle}>
              <Btn size="sm" onClick={() => void agreeAndTranslate()}>
                同意并翻译
              </Btn>
              <Btn size="sm" onClick={onClose}>
                取消
              </Btn>
            </div>
          </div>
        )}

        {phase === "loading" && (
          <div>
            <p style={{ fontSize: 14, margin: "0 0 12px" }}>正在翻译，请稍候…</p>
            <div style={rowStyle}>
              <Btn size="sm" onClick={() => void cancelTranslate()}>
                取消
              </Btn>
            </div>
          </div>
        )}

        {phase === "result" && result && (
          <div>
            <div
              style={{
                fontSize: 15,
                lineHeight: 1.6,
                whiteSpace: "pre-wrap",
                wordBreak: "break-word",
                marginBottom: 10,
              }}
            >
              {result.text}
            </div>
            <div style={{ fontSize: 12, opacity: 0.65, marginBottom: 12 }}>
              {result.mode === "local_direct" ? "客户端直连" : "服务端代理"} · {result.provider} ·{" "}
              {result.targetLanguage}
            </div>
            <div style={rowStyle}>
              <Btn size="sm" onClick={() => void runTranslate()}>
                重新翻译
              </Btn>
              <Btn size="sm" onClick={onClose}>
                完成
              </Btn>
            </div>
          </div>
        )}

        {phase === "error" && (
          <div role="alert">
            <p style={{ fontSize: 14, color: "#c0392b", margin: "0 0 6px" }}>{errorMessage}</p>
            {errorCode ? (
              <p style={{ fontSize: 12, opacity: 0.6, margin: "0 0 12px" }}>错误码：{errorCode}</p>
            ) : null}
            <div style={rowStyle}>
              {errorCode !== "TRANSLATION_DISABLED" && errorCode !== "WEB_UNSUPPORTED" && (
                <Btn size="sm" onClick={() => void runTranslate()}>
                  重试
                </Btn>
              )}
              <Btn size="sm" onClick={onClose}>
                关闭
              </Btn>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

export default TranslateSheet;
