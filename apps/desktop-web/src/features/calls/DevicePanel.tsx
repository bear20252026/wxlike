/**
 * G09 设备与权限面板（G09-03 设备/TURN，G09-04 E2EE 状态）。
 *
 * 只经 core_dispatch 走 rtc.device.list / rtc.device.select /
 * rtc.turn.credentials / rtc.e2ee.status。
 *
 * 诚实口径：原生采集桥（G10/G12）未挂载时 rtc.device.list 返回 NOT_IMPLEMENTED，
 * 面板直接展示桥给的原因（例如“无可用麦克风：原生设备桥未挂载…”），
 * 不渲染空设备列表冒充“没有设备”，也不写死权限已授予。
 */

import { useCallback, useEffect, useState } from "react";
import { Banner, GhostButton, PrimaryButton, Spinner } from "../content/ui";
import { CallsClient } from "./core-client";
import { useCallsClient } from "./use-calls-client";
import type { DeviceListData, E2eeStatusData, TurnCredentialsData } from "./actions";

export interface DevicePanelProps {
  client?: CallsClient;
  /** 当前通话 id，用于 TURN 凭据申请；可空（手动输入）。 */
  callId?: string;
}

const KINDS = [
  { value: "microphone", label: "麦克风" },
  { value: "speaker", label: "扬声器" },
  { value: "camera", label: "摄像头" },
  { value: "screen", label: "屏幕" },
] as const;

export function DevicePanel({ client: injected, callId = "" }: DevicePanelProps) {
  const hookClient = useCallsClient();
  const client = injected ?? hookClient;

  const [devices, setDevices] = useState<DeviceListData | null>(null);
  const [loadingDevices, setLoadingDevices] = useState(false);
  const [deviceError, setDeviceError] = useState("");

  const [kind, setKind] = useState<string>("microphone");
  const [deviceId, setDeviceId] = useState("");
  const [selectMsg, setSelectMsg] = useState("");
  const [selectError, setSelectError] = useState("");
  const [selecting, setSelecting] = useState(false);

  const [turnCallId, setTurnCallId] = useState(callId);
  const [turn, setTurn] = useState<TurnCredentialsData | null>(null);
  const [turnError, setTurnError] = useState("");
  const [turnBusy, setTurnBusy] = useState(false);

  const [e2ee, setE2ee] = useState<E2eeStatusData | null>(null);
  const [e2eeError, setE2eeError] = useState("");
  const [e2eeBusy, setE2eeBusy] = useState(false);

  const loadDevices = useCallback(async () => {
    setLoadingDevices(true);
    setDeviceError("");
    try {
      const resp = await client.deviceList();
      if (!resp.ok) {
        // 例如 NOT_IMPLEMENTED：原生桥未挂载。原样展示真实原因。
        setDeviceError(resp.error.message);
        setDevices(null);
        return;
      }
      setDevices(resp.data);
    } catch (err) {
      setDeviceError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoadingDevices(false);
    }
  }, [client]);

  useEffect(() => {
    void loadDevices();
  }, [loadDevices]);

  const selectDevice = async () => {
    if (!deviceId.trim()) {
      setSelectError("请填写设备 ID（枚举不可用时可手动指定）");
      return;
    }
    setSelecting(true);
    setSelectError("");
    setSelectMsg("");
    try {
      const resp = await client.deviceSelect({
        kind: kind as "microphone" | "speaker" | "camera" | "screen",
        device_id: deviceId.trim(),
      });
      if (!resp.ok) {
        setSelectError(resp.error.message);
        return;
      }
      setSelectMsg("设备选择请求已被桥接受（具体采集由原生桥执行）");
    } catch (err) {
      setSelectError(err instanceof Error ? err.message : String(err));
    } finally {
      setSelecting(false);
    }
  };

  const requestTurn = async () => {
    if (!turnCallId.trim()) {
      setTurnError("请填写 call_id 以申请 TURN 凭据");
      return;
    }
    setTurnBusy(true);
    setTurnError("");
    setTurn(null);
    try {
      const resp = await client.turnCredentials({ call_id: turnCallId.trim() });
      if (!resp.ok) {
        setTurnError(resp.error.message);
        return;
      }
      setTurn(resp.data);
    } catch (err) {
      setTurnError(err instanceof Error ? err.message : String(err));
    } finally {
      setTurnBusy(false);
    }
  };

  const loadE2ee = async () => {
    setE2eeBusy(true);
    setE2eeError("");
    setE2ee(null);
    try {
      const resp = await client.e2eeStatus();
      if (!resp.ok) {
        setE2eeError(resp.error.message);
        return;
      }
      setE2ee(resp.data);
    } catch (err) {
      setE2eeError(err instanceof Error ? err.message : String(err));
    } finally {
      setE2eeBusy(false);
    }
  };

  const deviceList = devices?.devices ?? [];

  return (
    <section className="space-y-5 rounded-xl border border-zinc-200 bg-white p-5">
      <header>
        <h2 className="text-base font-semibold text-zinc-800">设备与权限</h2>
        <p className="mt-1 text-xs text-zinc-500">
          设备枚举/采集依赖 G10/G12 原生桥；未接入时这里显示真实原因，不伪造设备或权限。
        </p>
      </header>

      {/* 设备枚举 */}
      <div className="space-y-2">
        <div className="flex items-center justify-between">
          <h3 className="text-sm font-medium text-zinc-700">可用设备</h3>
          <GhostButton onClick={loadDevices} disabled={loadingDevices}>
            {loadingDevices ? <Spinner /> : null}
            重新枚举
          </GhostButton>
        </div>
        {deviceError ? <Banner tone="error" text={deviceError} /> : null}
        {!deviceError && deviceList.length === 0 && !loadingDevices ? (
          <p className="text-sm text-zinc-500">桥未返回设备列表（可能原生桥未挂载或当前无设备）。</p>
        ) : null}
        {deviceList.length > 0 ? (
          <ul className="divide-y divide-zinc-100 rounded-lg border border-zinc-200">
            {deviceList.map((d) => (
              <li key={d.id} className="flex items-center justify-between px-3 py-2 text-sm">
                <span className="text-zinc-800">{d.label || d.id}</span>
                <span className="text-xs text-zinc-500">
                  {d.kind ?? "unknown"} · {d.available === false ? "不可用" : "可用"}
                </span>
              </li>
            ))}
          </ul>
        ) : null}
      </div>

      {/* 手动选择 */}
      <div className="space-y-2">
        <h3 className="text-sm font-medium text-zinc-700">选择设备</h3>
        <div className="flex flex-wrap items-center gap-2">
          <select
            className="rounded-lg border border-zinc-300 px-2 py-1.5 text-sm"
            value={kind}
            onChange={(e) => setKind(e.target.value)}
          >
            {KINDS.map((k) => (
              <option key={k.value} value={k.value}>
                {k.label}
              </option>
            ))}
          </select>
          <input
            className="min-w-[180px] flex-1 rounded-lg border border-zinc-300 px-3 py-1.5 text-sm"
            value={deviceId}
            onChange={(e) => setDeviceId(e.target.value)}
            placeholder="device_id（枚举不可用时手动填写）"
          />
          <PrimaryButton onClick={selectDevice} busy={selecting}>
            选择
          </PrimaryButton>
        </div>
        {selectError ? <Banner tone="error" text={selectError} /> : null}
        {selectMsg ? <Banner tone="ok" text={selectMsg} /> : null}
      </div>

      {/* TURN */}
      <div className="space-y-2">
        <h3 className="text-sm font-medium text-zinc-700">TURN 中继凭据</h3>
        <div className="flex flex-wrap items-center gap-2">
          <input
            className="min-w-[180px] flex-1 rounded-lg border border-zinc-300 px-3 py-1.5 text-sm"
            value={turnCallId}
            onChange={(e) => setTurnCallId(e.target.value)}
            placeholder="call_id"
          />
          <GhostButton onClick={requestTurn} disabled={turnBusy}>
            {turnBusy ? <Spinner /> : null}
            申请凭据
          </GhostButton>
        </div>
        {turnError ? <Banner tone="error" text={turnError} /> : null}
        {turn ? (
          <div className="rounded-lg border border-zinc-200 bg-zinc-50 p-3 text-xs text-zinc-700">
            <p>用户名：{turn.username ?? "—"}</p>
            <p>有效期：{turn.ttl_secs ?? "—"} 秒</p>
            <p>
              服务器：{(turn.urls ?? []).join(", ") || "（服务端未返回 urls）"}
            </p>
            <p className="mt-1 text-zinc-500">凭据仅在 Rust 桥内使用，不回传前端明文密码。</p>
          </div>
        ) : null}
      </div>

      {/* E2EE */}
      <div className="space-y-2">
        <h3 className="text-sm font-medium text-zinc-700">端到端加密状态</h3>
        <GhostButton onClick={loadE2ee} disabled={e2eeBusy}>
          {e2eeBusy ? <Spinner /> : null}
          查询 E2EE 状态
        </GhostButton>
        {e2eeError ? <Banner tone="error" text={e2eeError} /> : null}
        {e2ee ? (
          <div className="rounded-lg border border-zinc-200 bg-zinc-50 p-3 text-xs text-zinc-700">
            <p>状态：{e2ee.status ?? "unknown"}</p>
            {e2ee.reason ? <p className="mt-1 text-zinc-600">原因：{e2ee.reason}</p> : null}
            {e2ee.fingerprint ? <p className="mt-1">指纹：{e2ee.fingerprint}</p> : null}
            <p className="mt-1 text-zinc-500">
              仅当密钥分发通道与密钥环均就绪时才显示 active；否则不宣称加密已开启。
            </p>
          </div>
        ) : null}
      </div>
    </section>
  );
}
