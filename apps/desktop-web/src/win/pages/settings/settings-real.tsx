/**
 * 设置弹窗「真实态」面板（isDemoMode() === false 时渲染）。
 *
 * 数据唯一来源：win/service barrel（useSettings/useAuth/useDesktopAppService）。
 * - 开关/下拉/滑杆受控于 settings.preferences；写失败由 service 回滚快照，控件自动回退，
 *   页面 catch 后 toast 暴露 ServiceError。
 * - 已接真：存储状态/路径/清缓存（storage.*）、开机自启（platform.autostart.*）、
 *   系统通知自测（platform.notification.show）。
 * - 桥里没有 / service 未暴露的能力（存储位置迁移、应用内更新、资料编辑等）
 *   一律渲染「当前版本未实现」禁用态 + 一行说明，点击给明确提示，不静默、不造假成功。
 * - 服务器配置保存后只提示「需重新连接」，不假装已重连。
 *
 * 视觉骨架与演示态一致（复用 wx-setting / wx-scrow / wx-plugin-row 等既有 class），
 * 仅在真实态追加少量状态/说明样式（见 settings.css 末尾）。
 */
import { useCallback, useEffect, useState } from "react";
import { Icon } from "../../icons";
import { Avatar, Btn, SectionTitle, SettingRow, Switch, useToast } from "../../ui";
import { getWinBridgeApi, useAuth, useDesktopAppService, useSettings } from "../../service";
import {
  type WinAppInfo,
  type WinAutostartStatus,
  type WinStorageLocation,
  type WinStorageStatus,
} from "../../service/app-service";
import { isMac } from "../../platform";
import {
  AppearanceControl,
  KeyCap,
  MiniSelect,
  UnavailableButton,
  UnavailableNote,
  displayCombo,
  errMessage,
} from "./settings-shared";
import { usePreferences } from "./use-preferences";
import { TranslateDirectSettings } from "./translate-direct-settings";
import { SessionManagerModal } from "./session-manager-modal";
import { AsyncView } from "../../components/AsyncView";

/** 字节数人性化展示（存储状态真实占用，不做 mock 四舍五入）。 */
function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const i = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  return `${(bytes / 1024 ** i).toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
}

/* ============================== 通用 ============================== */

function usePrefAction() {
  const toast = useToast();
  const { update } = usePreferences();
  return async (patch: Record<string, unknown>, successText?: string) => {
    try {
      await update(patch);
      if (successText) toast(successText);
    } catch (e) {
      // service 已回滚 preferences 快照，受控开关/下拉自动回到旧值。
      toast(`设置保存失败，已回滚：${errMessage(e)}`);
    }
  };
}

function PreferenceError({ message, onRetry }: { message: string; onRetry: () => void }) {
  return (
    <div className="wx-set-error" role="alert">
      <span>偏好设置读取失败：{message}</span>
      <Btn size="sm" onClick={onRetry}>
        重试
      </Btn>
    </div>
  );
}

/* ============================== 通用 tab ============================== */

const LANGUAGE_OPTIONS = [
  { value: "system", label: "跟随系统" },
  { value: "zh-CN", label: "简体中文" },
  { value: "en-US", label: "English" },
];
const TRANSLATE_OPTIONS = [
  { value: "current", label: "当前 WxLike 使用的语言" },
  { value: "zh-CN", label: "简体中文" },
  { value: "en-US", label: "English" },
  { value: "ja-JP", label: "日本語" },
];

export function GeneralPaneReal() {
  const { prefs, loading, error, reload } = usePreferences();
  const save = usePrefAction();

  // 首屏偏好加载/失败统一走 AsyncView（loading / error-retryable），错误码与文案真实上屏。
  if ((loading || error) && Object.keys(prefs).length === 0) {
    return (
      <AsyncView
        state={loading ? "loading" : "error-retryable"}
        loadingText="正在加载偏好设置…"
        error={error}
        errorTitle="偏好设置读取失败"
        onRetry={() => void reload()}
        testId="prefs-async"
      />
    );
  }

  const fontPct = typeof prefs.font_size === "number" ? prefs.font_size : 34;

  return (
    <div>
      {error ? <PreferenceError message={error.message} onRetry={() => void reload()} /> : null}
      <SectionTitle>界面与显示</SectionTitle>
      <SettingRow name="外观" control={<AppearanceControl />} />
      <SettingRow
        name="字体大小"
        control={
          <div className="wx-fontslider-wrap">
            <input
              className="wx-fontslider"
              type="range"
              min={0}
              max={100}
              value={fontPct}
              aria-label="字体大小"
              onChange={(e) => void save({ font_size: Number(e.target.value) })}
              style={{
                background: `linear-gradient(to right, var(--wx-brand) 0%, var(--wx-brand) ${fontPct}%, var(--wx-border-strong) ${fontPct}%, var(--wx-border-strong) 100%)`,
              }}
            />
            <div className="wx-fontslider__scale">
              <span>小</span>
              <span>标准</span>
              <span>大</span>
            </div>
          </div>
        }
      />
      <SettingRow
        name="语言"
        control={
          <MiniSelect
            value={String(prefs.language ?? "system")}
            width={132}
            ariaLabel="界面语言"
            options={LANGUAGE_OPTIONS}
            onChange={(v) => void save({ language: v })}
          />
        }
      />
      <SettingRow
        name="将文字翻译为"
        desc="在聊天、网页及图片中使用翻译功能时，文字会被翻译为所选语言。"
        control={
          <MiniSelect
            value={String(prefs.translate_target ?? "current")}
            width={196}
            ariaLabel="翻译目标语言"
            options={TRANSLATE_OPTIONS}
            onChange={(v) => void save({ translate_target: v })}
          />
        }
      />
      <SettingRow
        name="自动翻译聊天中收到的消息"
        desc="开启后，所有聊天收到的消息会被自动翻译。"
        control={
          <Switch
            checked={Boolean(prefs.auto_translate)}
            onChange={(v) => void save({ auto_translate: v })}
            label="自动翻译聊天消息"
          />
        }
      />
      {/* 第二轮：客户端直连混元模式开关 + 本地 consent（独占组件，最小挂载） */}
      <TranslateDirectSettings />

      <SectionTitle>功能</SectionTitle>
      <SettingRow
        name="以只读的方式打开聊天中的文件"
        desc="开启后，可保护聊天中的文件不被修改。"
        control={
          <Switch
            checked={Boolean(prefs.read_only_files)}
            onChange={(v) => void save({ read_only_files: v })}
            label="只读打开聊天文件"
          />
        }
      />
      <div className="wx-setting-last">
        <SettingRow
          name="显示网络搜索历史"
          control={
            <Switch
              checked={Boolean(prefs.web_history)}
              onChange={(v) => void save({ web_history: v })}
              label="显示网络搜索历史"
            />
          }
        />
      </div>
    </div>
  );
}

/* ============================== 快捷键 tab ============================== */

/** 键位动作 id → 演示默认 Windows 键位（仅用于首屏展示；真实值以 preferences.shortcuts 为准）。 */
const DEFAULT_SHORTCUTS: Record<string, string> = {
  voice_message: "右 Alt",
  voice_input: "Ctrl+Win",
  voice_input_hold: "Ctrl+Win+Shift",
  screenshot: "Alt+A",
  lock: "Ctrl+L",
  toggle_window: "Ctrl+Alt+W",
};

/**
 * 系统级全局快捷键（platform.shortcut.register/unregister，tauri-plugin-global-shortcut）。
 * 与下方“应用内快捷键偏好”（preferences.shortcuts，仅本地键位展示）是两套东西：
 * 这里真正注册到操作系统，冲突/非法组合由桥返回错误，必须原样回显，失败不得标记已注册。
 * 注意：桥在按键按下时经 core 事件总线发 platform.shortcut（{accelerator}），
 * 具体“显示/隐藏窗口”由宿主侧消费；本组件只负责注册/注销与错误反馈。
 */
function GlobalShortcutManager() {
  const [accelerator, setAccelerator] = useState("CmdOrCtrl+Shift+K");
  // 仅记录本会话内“桥确认注册成功”的组合；没有 GET 接口，不臆造系统当前注册态。
  const [registeredAcc, setRegisteredAcc] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const onRegister = useCallback(async () => {
    const acc = accelerator.trim();
    if (!acc || busy) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const res = await getWinBridgeApi().shortcutRegister(acc);
      if (!res?.registered) {
        // 桥未抛错但也未确认：不假装成功。
        throw new Error("桥未确认注册（registered=false）");
      }
      setRegisteredAcc(acc);
      setNotice(`已注册全局快捷键：${acc}`);
    } catch (e) {
      // 冲突（已被占用）/非法组合/权限不足：回滚本地注册态并展示真实错误。
      setRegisteredAcc(null);
      setError(errMessage(e));
    } finally {
      setBusy(false);
    }
  }, [accelerator, busy]);

  const onUnregister = useCallback(async () => {
    if (!registeredAcc || busy) return;
    const acc = registeredAcc;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await getWinBridgeApi().shortcutUnregister(acc);
      setRegisteredAcc(null);
      setNotice(`已注销全局快捷键：${acc}`);
    } catch (e) {
      setError(errMessage(e));
    } finally {
      setBusy(false);
    }
  }, [registeredAcc, busy]);

  return (
    <div className="wx-scrow" style={{ flexDirection: "column", alignItems: "stretch", gap: 8, padding: "10px 0" }}>
      <div className="wx-scrow__label" style={{ fontWeight: 600 }}>
        系统全局快捷键
      </div>
      <div className="wx-scrow__sub" style={{ margin: 0 }}>
        注册到操作系统，应用在后台时也可触发；组合语法如 CmdOrCtrl+Shift+K，冲突时会提示。
      </div>
      <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
        <input
          type="text"
          className="wx-input"
          aria-label="全局快捷键组合"
          value={accelerator}
          disabled={busy}
          onChange={(e) => setAccelerator(e.target.value)}
          placeholder="CmdOrCtrl+Shift+K"
          style={{ width: 220, height: 30, padding: "0 10px" }}
        />
        <Btn size="sm" onClick={() => void onRegister()} disabled={busy || !accelerator.trim()}>
          {busy ? "处理中…" : "注册"}
        </Btn>
        <Btn size="sm" onClick={() => void onUnregister()} disabled={busy || !registeredAcc}>
          注销
        </Btn>
        {registeredAcc ? (
          <span className="wx-tiny" role="status">
            本次会话已注册：{registeredAcc}
          </span>
        ) : null}
      </div>
      {notice ? (
        <div className="wx-set-error" role="status" style={{ color: "var(--wx-success, #30a46c)" }}>
          <span>{notice}</span>
        </div>
      ) : null}
      {error ? (
        <div className="wx-set-error" role="alert">
          <span>全局快捷键操作失败：{error}</span>
        </div>
      ) : null}
    </div>
  );
}

export function ShortcutsPaneReal() {
  const toast = useToast();
  const { prefs, update } = usePreferences();
  const shortcuts =
    prefs.shortcuts && typeof prefs.shortcuts === "object"
      ? (prefs.shortcuts as Record<string, unknown>)
      : {};
  const scope = String(prefs.shortcut_scope ?? "chat");

  const valueOf = (id: string): string => {
    const v = shortcuts[id];
    if (typeof v === "string") return v;
    return DEFAULT_SHORTCUTS[id] ?? "";
  };

  const persist = async (patch: Record<string, unknown>, okText?: string) => {
    try {
      await update(patch);
      if (okText) toast(okText);
    } catch (e) {
      toast(`快捷键保存失败，已回滚：${errMessage(e)}`);
    }
  };

  const clearKey = (id: string) => {
    void persist({ shortcuts: { ...shortcuts, [id]: "" } }, "已清除该快捷键");
  };
  const restoreDefaults = () => {
    void persist({ shortcuts: {} }, "已恢复默认快捷键");
  };

  const keyText = (id: string) => {
    const raw = valueOf(id);
    return raw ? displayCombo(raw) : "未设置";
  };

  return (
    <div>
      <GlobalShortcutManager />
      <div className="wx-scrow">
        <div className="wx-scrow__label">发送消息</div>
        <div className="wx-scrow__ctrl">
          <KeyCap
            accent
            readOnly
            title="发送消息为固定快捷键，当前版本只读"
            onClick={() => toast("发送消息快捷键为固定项，当前版本只读")}
          >
            {isMac ? "↩" : "Enter"}
          </KeyCap>
        </div>
      </div>

      <div className="wx-scrow">
        <div className="wx-scrow__label">发语音消息</div>
        <div className="wx-scrow__ctrl">
          <span className="wx-scrow__hold">按住</span>
          <KeyCap clearable onClear={() => clearKey("voice_message")}>
            {keyText("voice_message")}
          </KeyCap>
        </div>
      </div>

      <div className="wx-scrow">
        <div className="wx-scrow__label">语音输入文字</div>
        <div className="wx-scrow__ctrl" style={{ flexDirection: "column", alignItems: "flex-end", gap: 6 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <span className="wx-scrow__hold">按住</span>
            <KeyCap clearable onClear={() => clearKey("voice_input")}>
              {keyText("voice_input")}
            </KeyCap>
          </div>
          <div className="wx-scrow__sub" style={{ marginTop: 0 }}>
            <span className="wx-scrow__subhint">按下开始，再按结束</span>
            <KeyCap clearable onClear={() => clearKey("voice_input_hold")}>
              {keyText("voice_input_hold")}
            </KeyCap>
          </div>
        </div>
      </div>

      <div className="wx-scrow">
        <div className="wx-scrow__label">截图</div>
        <div className="wx-scrow__ctrl">
          <KeyCap clearable onClear={() => clearKey("screenshot")}>
            {keyText("screenshot")}
          </KeyCap>
        </div>
      </div>

      <div className="wx-scrow">
        <div className="wx-scrow__label">锁定</div>
        <div className="wx-scrow__ctrl">
          <KeyCap clearable onClear={() => clearKey("lock")}>
            {keyText("lock")}
          </KeyCap>
        </div>
      </div>

      <div className="wx-scrow">
        <div className="wx-scrow__label">显示/隐藏窗口</div>
        <div className="wx-scrow__ctrl">
          <KeyCap clearable onClear={() => clearKey("toggle_window")}>
            {keyText("toggle_window")}
          </KeyCap>
        </div>
      </div>

      <div className="wx-scrow wx-scrow--indent">
        <div className="wx-scrow__label">– 控制范围</div>
        <div className="wx-scrow__ctrl">
          <MiniSelect
            value={scope}
            width={172}
            ariaLabel="快捷键控制范围"
            options={[
              { value: "chat", label: "仅聊天相关窗口" },
              { value: "all", label: "所有窗口" },
            ]}
            onChange={(v) => void persist({ shortcut_scope: v })}
          />
        </div>
      </div>

      <div className="wx-scrow__footer">
        <Btn onClick={restoreDefaults}>恢复默认设置</Btn>
      </div>
    </div>
  );
}

/* ============================== 账号与存储 tab ============================== */

function isValidBaseUrl(raw: string): boolean {
  try {
    const u = new URL(raw);
    return u.protocol === "http:" || u.protocol === "https:";
  } catch {
    return false;
  }
}

function ServerConfigSection() {
  const toast = useToast();
  const svc = useDesktopAppService();
  const settings = useSettings();
  const [draft, setDraft] = useState("");
  const [inlineError, setInlineError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    void svc.settings.getServerConfig().catch(() => {
      /* 错误落入 settings 域快照 error，AccountPane 顶部统一提示 */
    });
  }, [svc]);

  useEffect(() => {
    if (settings.serverConfig?.base_url) setDraft(settings.serverConfig.base_url);
  }, [settings.serverConfig?.base_url]);

  const save = async () => {
    const url = draft.trim();
    if (!url) {
      setInlineError("请输入服务器地址");
      return;
    }
    if (!isValidBaseUrl(url)) {
      setInlineError("服务器地址不合法：需以 http:// 或 https:// 开头");
      return;
    }
    setInlineError(null);
    setSaving(true);
    try {
      await svc.settings.setServerConfig(url);
      // 桥已持久化并触发重连事件；前端不假装已重连，明确提示需重新连接。
      toast("服务器地址已保存，需重新连接后生效");
    } catch (e) {
      setInlineError(errMessage(e));
      toast(`服务器配置保存失败：${errMessage(e)}`);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="wx-server">
      <SectionTitle>服务器配置</SectionTitle>
      <div className="wx-server__row">
        <input
          className="wx-server__input"
          value={draft}
          placeholder="http://127.0.0.1:8099"
          aria-label="服务器地址"
          onChange={(e) => {
            setDraft(e.target.value);
            if (inlineError) setInlineError(null);
          }}
        />
        <Btn size="sm" variant="primary" disabled={saving} onClick={() => void save()}>
          {saving ? "保存中…" : "保存"}
        </Btn>
      </div>
      {inlineError ? (
        <div className="wx-server__error" role="alert">
          {inlineError}
        </div>
      ) : (
        <div className="wx-server__hint">保存后需重新连接，当前不会自动完成重连。</div>
      )}
      {settings.serverConfig?.default_base_url ? (
        <div className="wx-server__default">默认地址：{settings.serverConfig.default_base_url}</div>
      ) : null}
    </div>
  );
}

/** 存储空间：storage.status + storage.location 真实目录占用/路径；清理只删 cache/。 */
function StorageSection() {
  const toast = useToast();
  const [status, setStatus] = useState<WinStorageStatus | null>(null);
  const [location, setLocation] = useState<WinStorageLocation | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<unknown>(null);
  const [clearing, setClearing] = useState(false);

  const refresh = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const api = getWinBridgeApi();
      const [s, l] = await Promise.all([api.storageStatus(), api.storageLocation()]);
      setStatus(s);
      setLocation(l);
    } catch (e) {
      // 保留原始 ServiceError/Error，交给 AsyncView 展示真实错误码。
      setError(e);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const clearCache = async () => {
    if (clearing) return;
    setClearing(true);
    try {
      const res = await getWinBridgeApi().storageCacheClear();
      toast(`已清理 ${formatBytes(res.freed_bytes)} 缓存`);
      await refresh();
    } catch (e) {
      toast(`清理缓存失败：${errMessage(e)}`);
    } finally {
      setClearing(false);
    }
  };

  const dataDir = location?.path || status?.data_dir || "";
  const cacheBytes = status?.cache_bytes ?? 0;

  return (
    <div>
      <SectionTitle>存储空间</SectionTitle>
      <AsyncView
        state={loading ? "loading" : error ? "error-retryable" : "ready"}
        loadingText="正在读取真实存储占用…"
        error={error}
        errorTitle="存储状态读取失败"
        onRetry={() => void refresh()}
        testId="storage-async"
      >
          <div className="wx-storage-meta">
            <div>数据目录：{dataDir || "未解析到"}</div>
            <div className="wx-tiny">
              {location?.exists ? (location.writable ? "目录可写" : "目录不可写") : "目录尚不存在"}
              {status?.db_path ? ` · 本地库 ${formatBytes(status.message_bytes ?? 0)}` : ""}
            </div>
            <div className="wx-tiny">
              总占用 {formatBytes(status?.total_bytes ?? 0)} · 缓存 {formatBytes(cacheBytes)} · 媒体{" "}
              {formatBytes(status?.media_bytes ?? 0)}
            </div>
          </div>
          <div style={{ display: "flex", gap: 8, marginTop: 10, flexWrap: "wrap" }}>
            <Btn size="sm" variant="primary" disabled={clearing || cacheBytes <= 0} onClick={() => void clearCache()}>
              {clearing ? "清理中…" : `清理缓存${cacheBytes > 0 ? `（${formatBytes(cacheBytes)}）` : ""}`}
            </Btn>
            {/* 存储位置迁移 action 不存在（storage.location.set 未实现），保持禁用 + 原因。 */}
            <UnavailableButton label="更改存储位置" reason="桥无存储位置迁移 action（storage.location.set 缺失），当前仅支持查看真实路径与清理 cache/" />
          </div>
      </AsyncView>
    </div>
  );
}

/** 开机自启：platform.autostart.get/set 走 tauri-plugin-autostart 真插件。 */
function AutostartSection() {
  const toast = useToast();
  const [status, setStatus] = useState<WinAutostartStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    getWinBridgeApi()
      .autostartGet()
      .then(setStatus)
      .catch((e: unknown) => setError(errMessage(e)));
  }, []);

  const toggle = async (value: boolean) => {
    if (busy) return;
    setBusy(true);
    try {
      await getWinBridgeApi().autostartSet(value);
      setStatus((s) => (s ? { ...s, enabled: value } : s));
      toast(value ? "已开启开机自启" : "已关闭开机自启");
    } catch (e) {
      toast(`开机自启设置失败：${errMessage(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div>
      <SectionTitle>开机启动</SectionTitle>
      {error ? (
        <UnavailableNote reason={`开机自启不可用：${error}`} />
      ) : (
        <>
          <SettingRow
            name="开机自动启动"
            desc={status?.mechanism ?? "tauri-plugin-autostart（macOS LaunchAgent / Windows 注册表 Run）"}
            control={
              <Switch
                checked={Boolean(status?.enabled)}
                onChange={(v) => void toggle(v)}
                disabled={busy || !status?.supported}
                label="开机自动启动"
              />
            }
          />
          {status?.artifact ? <div className="wx-tiny">系统工件：{status.artifact}</div> : null}
        </>
      )}
    </div>
  );
}

export function AccountPaneReal() {
  const auth = useAuth();
  const settings = useSettings();
  const service = useDesktopAppService();
  const toast = useToast();
  const account = auth.account;
  const [signingOut, setSigningOut] = useState(false);
  const [securityOpen, setSecurityOpen] = useState(false);

  const signOut = async () => {
    if (signingOut) return;
    setSigningOut(true);
    try {
      // service 内部走 beginSessionBoundary：generation++ 并清空五域与游标，
      // 宿主层 useAuthGate 观察到 signed_out 后自动回 #/login。
      await service.auth.logout();
      toast("已退出登录");
    } catch (e) {
      toast(errMessage(e));
    } finally {
      setSigningOut(false);
    }
  };

  return (
    <div>
      <div className="wx-storage-head">
        <Avatar name={account?.name ?? "未登录"} size={48} radius={8} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <div style={{ fontSize: 15, fontWeight: 600 }}>{account?.name ?? "未登录"}</div>
          <div className="wx-tiny" style={{ marginTop: 2 }}>
            {account ? `WxLike 账号 · ${account.user_id}` : "尚未登录"}
          </div>
        </div>
        <UnavailableButton label="编辑资料" reason="资料编辑（relations.profile / note.set）未在桌面 service 暴露" />
      </div>

      <SettingRow
        name="登录设备与会话"
        desc="查看已登录会话与设备，下线其他设备或撤销指定会话（需服务端 step-up 校验）"
        control={
          <Btn size="sm" disabled={!account} onClick={() => setSecurityOpen(true)}>
            管理设备
          </Btn>
        }
      />

      {/* 退出登录：唯一真实入口（TitleBar 不放按钮，避免改动既定视觉）。
          仅登录态可点；失败时如实报错，不做"已退出"的假反馈。 */}
      <div className="wx-logout-row">
        <div style={{ flex: 1, minWidth: 0 }}>
          <div style={{ fontSize: 13 }}>退出登录</div>
          <div className="wx-tiny" style={{ marginTop: 2 }}>
            {account ? "退出后本地会话与消息投影会被清空，需重新扫码或密码登录" : "当前未登录"}
          </div>
        </div>
        <Btn variant="danger" size="sm" disabled={signingOut || !account} onClick={() => void signOut()}>
          {signingOut ? "退出中…" : "退出登录"}
        </Btn>
      </div>

      <ServerConfigSection />

      {settings.error ? (
        <div className="wx-set-error" role="alert">
          <span>服务器配置读取失败：{settings.error.message}</span>
        </div>
      ) : null}

      <StorageSection />
      <AutostartSection />
      <SessionManagerModal open={securityOpen} onClose={() => setSecurityOpen(false)} />
    </div>
  );
}

/* ============================== 通知 tab ============================== */

/** 系统通知自测：platform.notification.show 走 tauri-plugin-notification 真插件。 */
function NotifyTestButton() {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const send = async () => {
    if (busy) return;
    setBusy(true);
    try {
      await getWinBridgeApi().notificationShow("WxLike 测试通知", "系统通知通道正常");
      toast("已发送测试通知");
    } catch (e) {
      toast(`通知发送失败：${errMessage(e)}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Btn size="sm" variant="primary" disabled={busy} onClick={() => void send()}>
      {busy ? "发送中…" : "发送测试通知"}
    </Btn>
  );
}

export function NotifyPaneReal() {
  const { prefs } = usePreferences();
  const save = usePrefAction();
  return (
    <div>
      <SectionTitle>消息通知</SectionTitle>
      <SettingRow name="系统通知自测" desc="经 tauri-plugin-notification 发送一条本地系统通知。" control={<NotifyTestButton />} />
      <SettingRow
        name="新消息通知"
        desc="接收聊天与群聊的新消息提醒"
        control={
          <Switch
            checked={Boolean(prefs.notify_new_message)}
            onChange={(v) => void save({ notify_new_message: v })}
            label="新消息通知"
          />
        }
      />
      <SettingRow
        name="消息提示音"
        control={
          <Switch
            checked={Boolean(prefs.notify_sound)}
            onChange={(v) => void save({ notify_sound: v })}
            label="消息提示音"
          />
        }
      />
      <SettingRow
        name="桌面通知弹层"
        desc="在桌面右下角显示系统通知卡片（含消息预览）"
        control={
          <Switch
            checked={Boolean(prefs.notification_preview)}
            onChange={(v) => void save({ notification_preview: v })}
            label="桌面通知弹层"
          />
        }
      />
      <SettingRow
        name="震动提醒"
        control={
          <Switch
            checked={Boolean(prefs.notify_vibrate)}
            onChange={(v) => void save({ notify_vibrate: v })}
            label="震动提醒"
          />
        }
      />
      <SettingRow
        name="免打扰时段"
        desc="22:00 – 08:00 仅保留红点，不弹出通知"
        control={
          <Switch
            checked={Boolean(prefs.dnd_enabled)}
            onChange={(v) => void save({ dnd_enabled: v })}
            label="免打扰时段"
          />
        }
      />
    </div>
  );
}

/* ============================== 插件 tab ============================== */

const PLUGINS = [
  { name: "截图增强", desc: "区域截图、标注与贴图，快捷键 Alt+A", icon: "scissors" },
  { name: "快捷回复", desc: "常用语一键发送，支持变量插入", icon: "chat" },
  { name: "翻译助手", desc: "聊天消息与图片文字翻译", icon: "article" },
  { name: "文件传输", desc: "跨设备文件传输与断点续传", icon: "folder" },
];
const DEFAULT_PLUGIN_STATE: Record<string, boolean> = {
  截图增强: true,
  快捷回复: true,
  翻译助手: false,
  文件传输: true,
};

export function PluginsPaneReal() {
  const { prefs } = usePreferences();
  const save = usePrefAction();
  const stored = prefs.plugins && typeof prefs.plugins === "object" ? (prefs.plugins as Record<string, boolean>) : {};
  const merged = { ...DEFAULT_PLUGIN_STATE, ...stored };

  const toggle = (name: string, v: boolean) => {
    void save({ plugins: { ...merged, [name]: v } });
  };

  return (
    <div>
      <SectionTitle>已安装插件</SectionTitle>
      {PLUGINS.map((p) => (
        <div className="wx-plugin-row" key={p.name}>
          <span className="wx-plugin-ico">
            <Icon name={p.icon} size={18} />
          </span>
          <div className="wx-plugin-row__main">
            <div className="wx-plugin-row__name">{p.name}</div>
            <div className="wx-plugin-row__desc">{p.desc}</div>
          </div>
          <Switch checked={Boolean(merged[p.name])} onChange={(v) => toggle(p.name, v)} label={p.name} />
        </div>
      ))}
    </div>
  );
}

/* ============================== 关于 tab ============================== */

/**
 * 版本口径（权威来源）：
 *  - 运行时权威：ui/src-tauri/Cargo.toml 的 `version`，经 Rust `app.info`
 *    （CARGO_PKG_VERSION）由桥返回；About 优先显示它。
 *  - 前端构建常量：apps/desktop-web/package.json 的 `version`，由 vite.config.ts
 *    注入为 import.meta.env.VITE_APP_VERSION；仅在桥不可用（web/预览/旧壳）时回退。
 *  - ui/src-tauri/tauri.conf.json 的 `version` 需与上述两处保持一致（Tauri 打包元数据）。
 *  当前桌面 coherent 版本为 0.6.0；发版时必须同步修改 package.json(+package-lock 根与 packages[""])、
 *  ui/src-tauri/Cargo.toml(+Cargo.lock wxlike-ui)、tauri.conf.json，勿与 Android 0.5.2 混版。
 */
const FALLBACK_BUILD_VERSION = import.meta.env.VITE_APP_VERSION ?? "0.0.0";

export function AboutPaneReal() {
  const [appInfo, setAppInfo] = useState<WinAppInfo | null>(null);
  const [versionSource, setVersionSource] = useState<"app.info" | "build-constant">("build-constant");

  useEffect(() => {
    let cancelled = false;
    getWinBridgeApi()
      .appInfo()
      .then((info) => {
        // 只有桥确实返回非空 version 才采用；否则保持构建常量回退，不伪造 app.info。
        if (!cancelled && info && typeof info.version === "string" && info.version) {
          setAppInfo(info);
          setVersionSource("app.info");
        }
      })
      .catch(() => {
        // web/预览或旧壳无 app.info：静默回退到 VITE_APP_VERSION（真实构建常量）。
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const version = appInfo?.version || FALLBACK_BUILD_VERSION;
  return (
    <div className="wx-about">
      <div className="wx-about__logo">
        <Icon name="chat" size={34} />
      </div>
      <div className="wx-about__name">WxLike {isMac ? "macOS" : "Windows"} 客户端</div>
      <div className="wx-about__ver">v{version}-{isMac ? "mac" : "win"} · 真实服务态</div>
      <div className="wx-about__meta">
        版本来源：
        {versionSource === "app.info"
          ? "app.info（Cargo.toml version / CARGO_PKG_VERSION，运行时权威）"
          : "构建常量 VITE_APP_VERSION（package.json version；桥不可用时回退）"}
        {appInfo?.commit ? <><br />构建提交：{appInfo.commit}</> : null}
        <br />
        React 19 + Vite + Tauri 2
        <br />
        设置经 DesktopAppService 读写；服务器切换后需重新连接
      </div>
      <div style={{ marginTop: 18 }}>
        <UnavailableButton
          label="检查更新"
          reason="应用内更新当前不可用：未集成 tauri-plugin-updater（无签名校验与静默安装通道，离线环境不能新增 crate），且服务端未提供桌面发布源；桥 app.update.check 结构化返回 NOT_IMPLEMENTED，不做下载安装"
        />
      </div>
    </div>
  );
}
