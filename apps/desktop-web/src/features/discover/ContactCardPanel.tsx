/**
 * G07-09 个人名片二维码（core_dispatch 动作面）。
 *
 * 名片码为 opaque capability + HMAC 签名 wire，带过期时间；支持生成/样式、
 * 解析、轮换（旧码立即失效）、全部撤销、扫码后经 G02 发起好友申请、
 * 保存/分享经 G04 MediaPort。桥/服务端动作面未装配时 card.* 回
 * NOT_IMPLEMENTED，面板如实展示，不生成可扫描的假名片。
 */

import { useState } from "react";
import {
  DISCOVER_ACTIONS,
  discoverCall,
  discoverErrorText,
} from "./actions";

const TTL_OPTIONS = [
  { label: "1 小时", value: 3_600_000 },
  { label: "24 小时", value: 86_400_000 },
  { label: "7 天", value: 604_800_000 },
];

export function ContactCardPanel() {
  const [ttlMs, setTtlMs] = useState(86_400_000);
  const [wire, setWire] = useState<string>("");
  const [scanned, setScanned] = useState("");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function run(action: string, params: Record<string, unknown>) {
    setError(null);
    setResult(null);
    setBusy(true);
    try {
      const data = await discoverCall<Record<string, unknown>>(action, params);
      setResult(JSON.stringify(data, null, 2));
      if (action === DISCOVER_ACTIONS.cardCreate && typeof data.wire === "string") {
        setWire(data.wire);
      }
    } catch (err) {
      setError(discoverErrorText(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="g07-panel" data-testid="g07-card-panel">
      <h3>个人名片二维码</h3>
      <p className="g07-hint">
        二维码内容带签名与过期时间，不承载完整资料；轮换后旧码立即失效，可一键全部撤销。
        好友申请走 G02，保存/分享走 G04 媒体能力。
      </p>

      <label>
        有效期
        <select
          data-testid="g07-card-ttl"
          value={ttlMs}
          onChange={(e) => setTtlMs(Number(e.target.value))}
        >
          {TTL_OPTIONS.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
      </label>

      <div className="g07-actions">
        <button
          type="button"
          data-testid="g07-card-create"
          disabled={busy}
          onClick={() => run(DISCOVER_ACTIONS.cardCreate, { ttl_ms: ttlMs, style: "spring_green" })}
        >
          生成名片码
        </button>
        <button
          type="button"
          data-testid="g07-card-rotate"
          disabled={busy}
          onClick={() => run(DISCOVER_ACTIONS.cardRotate, { ttl_ms: ttlMs })}
        >
          轮换（旧码失效）
        </button>
        <button
          type="button"
          data-testid="g07-card-revoke"
          disabled={busy}
          onClick={() => run(DISCOVER_ACTIONS.cardRevokeAll, {})}
        >
          全部撤销
        </button>
      </div>

      {wire ? (
        <pre data-testid="g07-card-wire" className="g07-result">
          {wire}
        </pre>
      ) : null}

      <label>
        扫码内容解析
        <textarea
          data-testid="g07-card-resolve-input"
          value={scanned}
          onChange={(e) => setScanned(e.target.value)}
          rows={2}
          placeholder="粘贴 wxlike://card/1?... 二维码内容"
        />
      </label>
      <div className="g07-actions">
        <button
          type="button"
          data-testid="g07-card-resolve"
          disabled={busy || !scanned.trim()}
          onClick={() => run(DISCOVER_ACTIONS.cardResolve, { scanned: scanned.trim() })}
        >
          解析名片
        </button>
        <button
          type="button"
          data-testid="g07-card-friend"
          disabled={busy || !scanned.trim()}
          onClick={() => run(DISCOVER_ACTIONS.cardRequestFriend, { scanned: scanned.trim() })}
        >
          发起好友申请
        </button>
        <button
          type="button"
          data-testid="g07-card-save"
          disabled={busy || !wire}
          onClick={() => run(DISCOVER_ACTIONS.cardSave, { wire })}
        >
          保存到相册
        </button>
        <button
          type="button"
          data-testid="g07-card-share"
          disabled={busy || !wire}
          onClick={() => run(DISCOVER_ACTIONS.cardShare, { wire })}
        >
          分享名片
        </button>
      </div>

      {error ? (
        <div role="alert" data-testid="g07-card-error" className="g07-error">
          {error}
        </div>
      ) : null}
      {result ? (
        <pre data-testid="g07-card-result" className="g07-result">
          {result}
        </pre>
      ) : null}
    </section>
  );
}
