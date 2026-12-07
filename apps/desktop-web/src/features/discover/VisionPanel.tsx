/**
 * G07-02 识物 / OCR / 语音 / 翻译入口（core_dispatch 动作面）。
 *
 * 与 ScanPanel 内旧 HTTP 阻塞切片互补：本面板只走 actions.ts 的
 * ocr.* / translate.* action。无模型/无密钥/桥未注册时，discoverCall 抛
 * NOT_IMPLEMENTED / DEPENDENCY_UNAVAILABLE，面板原样展示真实原因，
 * 绝不本地编造识别或翻译结果。
 */

import { useState } from "react";
import {
  DISCOVER_ACTIONS,
  discoverCall,
  discoverErrorText,
} from "./actions";

type VisionMode = "identify" | "ocr" | "transcribe" | "translate";

const MODE_LABEL: Record<VisionMode, string> = {
  identify: "识物",
  ocr: "OCR 文字识别",
  transcribe: "语音转写",
  translate: "文本翻译",
};

function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = String(reader.result ?? "");
      const comma = result.indexOf(",");
      resolve(comma >= 0 ? result.slice(comma + 1) : result);
    };
    reader.onerror = () => reject(reader.error ?? new Error("文件读取失败"));
    reader.readAsDataURL(file);
  });
}

export function VisionPanel() {
  const [mode, setMode] = useState<VisionMode>("identify");
  const [text, setText] = useState("");
  const [targetLang, setTargetLang] = useState("en");
  const [fileName, setFileName] = useState("");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [consent, setConsent] = useState<"unknown" | "granted" | "revoked">("unknown");

  async function run() {
    setError(null);
    setResult(null);
    setBusy(true);
    try {
      if (mode === "translate") {
        if (!text.trim()) {
          setError("请先输入要翻译的文本");
          return;
        }
        const data = await discoverCall<Record<string, unknown>>(
          DISCOVER_ACTIONS.translateText,
          { text: text.trim(), target_lang: targetLang },
        );
        setResult(JSON.stringify(data, null, 2));
        return;
      }
      const input = document.getElementById("g07-vision-file") as HTMLInputElement | null;
      const file = input?.files?.[0];
      if (!file) {
        setError("请先选择图片或音频文件");
        return;
      }
      const imageBase64 = await fileToBase64(file);
      const action =
        mode === "identify"
          ? DISCOVER_ACTIONS.ocrIdentify
          : mode === "ocr"
            ? DISCOVER_ACTIONS.ocrText
            : DISCOVER_ACTIONS.ocrTranscribe;
      const data = await discoverCall<Record<string, unknown>>(action, {
        image_base64: imageBase64,
        mime: file.type,
        filename: file.name,
      });
      setResult(JSON.stringify(data, null, 2));
    } catch (err) {
      setError(discoverErrorText(err));
    } finally {
      setBusy(false);
    }
  }

  async function grantConsent() {
    setError(null);
    try {
      await discoverCall(DISCOVER_ACTIONS.ocrConsentGrant, { scope: "vision" });
      setConsent("granted");
    } catch (err) {
      setError(discoverErrorText(err));
    }
  }

  async function revokeConsent() {
    setError(null);
    try {
      await discoverCall(DISCOVER_ACTIONS.ocrConsentRevoke, {});
      setConsent("revoked");
    } catch (err) {
      setError(discoverErrorText(err));
    }
  }

  return (
    <section className="g07-panel" data-testid="g07-vision-panel">
      <h3>识物 / OCR / 语音 / 翻译</h3>
      <p className="g07-hint">
        识别与翻译由真实模型服务 adapter 提供；未配置模型/密钥或桥未注册时会明确报错，
        不会生成样例结果。
      </p>

      <label>
        能力
        <select
          data-testid="g07-vision-mode"
          value={mode}
          onChange={(e) => {
            setMode(e.target.value as VisionMode);
            setResult(null);
            setError(null);
          }}
        >
          {(Object.keys(MODE_LABEL) as VisionMode[]).map((m) => (
            <option key={m} value={m}>
              {MODE_LABEL[m]}
            </option>
          ))}
        </select>
      </label>

      {mode === "translate" ? (
        <>
          <label>
            原文
            <textarea
              data-testid="g07-translate-text"
              value={text}
              onChange={(e) => setText(e.target.value)}
              rows={3}
              placeholder="输入要翻译的文本"
            />
          </label>
          <label>
            目标语言
            <input
              data-testid="g07-translate-lang"
              value={targetLang}
              onChange={(e) => setTargetLang(e.target.value)}
              placeholder="en / zh / ja …"
            />
          </label>
        </>
      ) : (
        <label>
          {mode === "transcribe" ? "音频文件" : "图片文件"}
          <input
            id="g07-vision-file"
            data-testid="g07-vision-file"
            type="file"
            accept={mode === "transcribe" ? "audio/*" : "image/*"}
            onChange={(e) => setFileName(e.target.files?.[0]?.name ?? "")}
          />
          {fileName ? <span className="g07-file-name">{fileName}</span> : null}
        </label>
      )}

      <div className="g07-actions">
        <button type="button" data-testid="g07-vision-run" disabled={busy} onClick={run}>
          {busy ? "处理中…" : `开始${MODE_LABEL[mode]}`}
        </button>
        <button type="button" data-testid="g07-vision-consent-grant" onClick={grantConsent}>
          授权本地处理
        </button>
        <button type="button" data-testid="g07-vision-consent-revoke" onClick={revokeConsent}>
          撤回授权
        </button>
      </div>
      <p className="g07-consent" data-testid="g07-vision-consent-state">
        授权状态：{consent === "granted" ? "已授权" : consent === "revoked" ? "已撤回" : "未知（以桥/服务端回执为准）"}
      </p>

      {error ? (
        <div role="alert" data-testid="g07-vision-error" className="g07-error">
          {error}
        </div>
      ) : null}
      {result ? (
        <pre data-testid="g07-vision-result" className="g07-result">
          {result}
        </pre>
      ) : null}
    </section>
  );
}
