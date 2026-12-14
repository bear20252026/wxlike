/**
 * 设置页「翻译链路（客户端直连）」面板（第二轮新增，独占文件）。
 *
 * 只经 core_dispatch 的 translate.local.* action 操作 Rust 侧 `DirectTranslationClient`：
 * - translate.local.mode.get / mode.set：local_direct（默认）/ server_proxy / off；
 * - translate.local.consent.status / grant / revoke：本地 consent（10 分钟 TTL，仅内存；token 不落盘）。
 *
 * 纯浏览器预览（非 Tauri 宿主）渲染禁用说明，不伪造已连接状态。
 * 挂载点：settings-real.tsx 的 GeneralPaneReal（翻译目标/自动翻译之后）。
 */
import { useEffect, useState } from "react";
import { Btn, SectionTitle, SettingRow } from "../../ui";
import { isHost } from "../../platform";
import { getWinBridgeApi } from "../../service";
import { ACTIONS } from "../../../shell/core-contract";
import { MiniSelect } from "./settings-shared";

type DirectMode = "local_direct" | "server_proxy" | "off";

const MODE_OPTIONS = [
  { value: "local_direct", label: "客户端直连（默认）" },
  { value: "server_proxy", label: "服务端代理（回退）" },
  { value: "off", label: "关闭翻译" },
];

interface ConsentStatusDto {
  granted: boolean;
  expiresAtMs: number;
}

function errorText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) {
    const msg = (e as { message?: unknown }).message;
    if (typeof msg === "string" && msg.trim()) return msg;
  }
  return String(e);
}

export function TranslateDirectSettings() {
  const [mode, setMode] = useState<DirectMode>("local_direct");
  const [consent, setConsent] = useState<ConsentStatusDto | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);

  // 走 core_dispatch 的 translate.local.* action（单例 client，失败抛 ServiceError）。
  const core = getWinBridgeApi();

  useEffect(() => {
    if (!isHost) return;
    let alive = true;
    core
      .callAction<string>(ACTIONS.translateLocalModeGet)
      .then((m) => {
        if (alive && (m === "local_direct" || m === "server_proxy" || m === "off")) setMode(m);
      })
      .catch(() => {
        /* 桥未挂载/旧宿主时保持默认展示，不报错刷屏 */
      });
    core
      .callAction<ConsentStatusDto>(ACTIONS.translateLocalConsentStatus)
      .then((s) => {
        if (alive) setConsent(s);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [core]);

  const refreshConsent = async () => {
    const s = await core.callAction<ConsentStatusDto>(ACTIONS.translateLocalConsentStatus);
    setConsent(s);
  };

  const changeMode = async (next: string) => {
    if (next === mode || busy) return;
    setBusy(true);
    setNote(null);
    try {
      await core.callAction(ACTIONS.translateLocalModeSet, { mode: next });
      setMode(next as DirectMode);
      setNote("翻译模式已切换，新请求立即生效。");
    } catch (e) {
      setNote(`模式切换失败：${errorText(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const grant = async () => {
    if (busy) return;
    setBusy(true);
    setNote(null);
    try {
      await core.callAction(ACTIONS.translateLocalConsentGrant, { ttlMs: 10 * 60 * 1000 });
      await refreshConsent();
      setNote("已授予本地翻译授权（10 分钟有效，仅存于本机内存）。");
    } catch (e) {
      setNote(`授权失败：${errorText(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const revoke = async () => {
    if (busy) return;
    setBusy(true);
    setNote(null);
    try {
      await core.callAction(ACTIONS.translateLocalConsentRevoke);
      await refreshConsent();
      setNote("已撤回本地翻译授权。");
    } catch (e) {
      setNote(`撤回失败：${errorText(e)}`);
    } finally {
      setBusy(false);
    }
  };

  if (!isHost) {
    return (
      <SettingRow
        name="客户端直连翻译"
        desc="翻译由桌面客户端在本机经 Rust 直连腾讯混元；当前为浏览器预览，宿主命令不可用。"
        control={<span style={{ fontSize: 12, opacity: 0.6 }}>仅桌面客户端可用</span>}
      />
    );
  }

  return (
    <>
      <SectionTitle>翻译链路（客户端直连）</SectionTitle>
      <SettingRow
        name="翻译模式"
        desc="local_direct：客户端进程内直连腾讯混元（默认，原文不经我方服务器）；server_proxy：经我方服务端回退；off：关闭翻译。"
        control={
          <MiniSelect
            value={mode}
            width={220}
            ariaLabel="翻译模式"
            options={MODE_OPTIONS}
            onChange={(v) => void changeMode(v)}
          />
        }
      />
      <SettingRow
        name="本地翻译授权"
        desc={
          consent?.granted
            ? `已授权，到期时间 ${new Date(consent.expiresAtMs).toLocaleString()}（仅本机内存，可随时撤回）。`
            : "翻译前需在本机同意；授权 10 分钟有效，匿名 token 仅存于 Rust 内存、不落盘。"
        }
        control={
          <span style={{ display: "inline-flex", gap: 8, alignItems: "center" }}>
            <Btn size="sm" onClick={() => void grant()}>
              同意授权
            </Btn>
            <Btn size="sm" onClick={() => void revoke()}>
              撤回
            </Btn>
          </span>
        }
      />
      {note ? (
        <div role="status" style={{ fontSize: 12, color: "var(--wx-text-secondary, #666)", margin: "2px 0 8px" }}>
          {note}
        </div>
      ) : null}
    </>
  );
}

export default TranslateDirectSettings;
