/**
 * 设置弹窗「真实态」面板（isDemoMode() === false 时渲染）。
 *
 * 数据唯一来源：win/service barrel（useSettings/useAuth/useDesktopAppService）。
 * - 开关/下拉/滑杆受控于 settings.preferences；写失败由 service 回滚快照，控件自动回退，
 *   页面 catch 后 toast 暴露 ServiceError。
 * - 桥里没有 / service 未暴露的能力（存储迁移、开机自启、检查更新、资料编辑等）
 *   一律渲染「当前版本未实现」禁用态 + 一行说明，点击给明确提示，不静默、不造假成功。
 * - 服务器配置保存后只提示「需重新连接」，不假装已重连。
 *
 * 视觉骨架与演示态一致（复用 wx-setting / wx-scrow / wx-plugin-row 等既有 class），
 * 仅在真实态追加少量状态/说明样式（见 settings.css 末尾）。
 */
import { useEffect, useState } from "react";
import { Icon } from "../../icons";
import { Avatar, Btn, SectionTitle, SettingRow, Switch, useToast } from "../../ui";
import { useAuth, useDesktopAppService, useSettings } from "../../service";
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

  if (error && Object.keys(prefs).length === 0) {
    return (
      <div>
        <SectionTitle>界面与显示</SectionTitle>
        <PreferenceError message={error.message} onRetry={() => void reload()} />
      </div>
    );
  }
  if (loading && Object.keys(prefs).length === 0) {
    return <div className="wx-setpane__lead">正在加载偏好设置…</div>;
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

export function AccountPaneReal() {
  const auth = useAuth();
  const settings = useSettings();
  const service = useDesktopAppService();
  const toast = useToast();
  const account = auth.account;
  const [signingOut, setSigningOut] = useState(false);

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

      <SectionTitle>存储空间</SectionTitle>
      {settings.error ? (
        <div className="wx-set-error" role="alert">
          <span>服务器/存储配置读取失败：{settings.error.message}</span>
        </div>
      ) : null}
      <div className="wx-unavailable-block">
        <UnavailableNote reason="存储状态读取（storage.status）未在桌面 service 暴露，不展示虚构用量" />
        <div style={{ display: "flex", gap: 8, marginTop: 10 }}>
          <UnavailableButton label="清理缓存" reason="缓存清理（storage.cache.clear）未在桌面 service 暴露" />
          <UnavailableButton label="更改存储位置" reason="桥无存储位置迁移 action（storage.location.set 缺失）" />
        </div>
      </div>

      <SectionTitle>开机启动</SectionTitle>
      <div className="wx-unavailable-block">
        <UnavailableNote reason="开机自启设置（platform.autostart.set）桥返回 NOT_IMPLEMENTED，当前版本未接入" />
        <div style={{ marginTop: 10 }}>
          <UnavailableButton label="开机自启" reason="platform.autostart.set 当前版本未实现" />
        </div>
      </div>
    </div>
  );
}

/* ============================== 通知 tab ============================== */

export function NotifyPaneReal() {
  const { prefs } = usePreferences();
  const save = usePrefAction();
  return (
    <div>
      <SectionTitle>消息通知</SectionTitle>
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

export function AboutPaneReal() {
  const version = import.meta.env.VITE_APP_VERSION ?? "0.0.0";
  return (
    <div className="wx-about">
      <div className="wx-about__logo">
        <Icon name="chat" size={34} />
      </div>
      <div className="wx-about__name">WxLike {isMac ? "macOS" : "Windows"} 客户端</div>
      <div className="wx-about__ver">v{version}-{isMac ? "mac" : "win"} · 真实服务态</div>
      <div className="wx-about__meta">
        React 19 + Vite + Tauri 2
        <br />
        设置经 DesktopAppService 读写；服务器切换后需重新连接
      </div>
      <div style={{ marginTop: 18 }}>
        <UnavailableButton label="检查更新" reason="应用内更新检查（app.info / 更新 action）未接入" />
      </div>
    </div>
  );
}
