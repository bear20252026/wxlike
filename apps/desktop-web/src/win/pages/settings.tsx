import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../icons";
import { Avatar, Btn, Modal, SectionTitle, SettingRow, Switch, useToast } from "../ui";
import { useTheme, type ThemeMode } from "../theme";
import { go } from "../router";
import { isMac, modKey, modKeyAlt, MENU_LABELS } from "../platform";
import { MacSheet } from "../macos/MacSheet";
import "./settings/settings.css";

/**
 * G5 设置弹窗（参考 14 通用-深色 / 15 快捷键-深色）。
 * 形态：浮在主界面之上的 760×660 居中弹窗；左侧 180 导航（选中铺绿），右侧分组行 + 控件。
 * 外观三态写 localStorage.wx.theme 并由 ThemeProvider 即时生效。
 * 其它 tab（账号与存储/通知/插件/关于）为同 token 推导的演示面板。
 */

const TABS = [
  { id: "account", label: "账号与存储", icon: "account" },
  { id: "general", label: "通用", icon: "gear" },
  { id: "shortcuts", label: "快捷键", icon: "up" },
  { id: "notify", label: "通知", icon: "bell" },
  { id: "plugins", label: "插件", icon: "plugin" },
  { id: "about", label: "关于", icon: "info" },
] as const;

/* ---------------- 外观三态 pill ---------------- */
function AppearanceControl() {
  const { mode, setMode } = useTheme();
  const opts: { id: ThemeMode; label: string; icon: string }[] = [
    { id: "system", label: "跟随系统", icon: "monitor" },
    { id: "light", label: "浅色", icon: "sun" },
    { id: "dark", label: "深色", icon: "moon" },
  ];
  return (
    <div className="wx-theme-seg" role="group" aria-label="外观主题">
      {opts.map((o) => (
        <button
          key={o.id}
          type="button"
          className={"wx-theme-seg__item" + (mode === o.id ? " is-on" : "")}
          aria-pressed={mode === o.id}
          onClick={() => setMode(o.id)}
        >
          <Icon name={o.icon} size={13} />
          {o.label}
        </button>
      ))}
    </div>
  );
}

/* ---------------- 字体大小滑杆 ---------------- */
function FontSlider() {
  const [pct, setPct] = useState(34);
  return (
    <div className="wx-fontslider-wrap">
      <input
        className="wx-fontslider"
        type="range"
        min={0}
        max={100}
        value={pct}
        aria-label="字体大小"
        onChange={(e) => setPct(Number(e.target.value))}
        style={{
          background: `linear-gradient(to right, var(--wx-brand) 0%, var(--wx-brand) ${pct}%, var(--wx-border-strong) ${pct}%, var(--wx-border-strong) 100%)`,
        }}
      />
      <div className="wx-fontslider__scale">
        <span>小</span>
        <span>标准</span>
        <span>大</span>
      </div>
    </div>
  );
}

/* ---------------- 迷你下拉（绿色箭头块） ---------------- */
function MiniSelect({
  value,
  options,
  onChange,
  width = 150,
  ariaLabel,
}: {
  value: string;
  options: { value: string; label: string }[];
  onChange?: (v: string) => void;
  width?: number;
  ariaLabel?: string;
}) {
  return (
    <span className="wx-miniselect" style={{ width }}>
      <select value={value} aria-label={ariaLabel} onChange={(e) => onChange?.(e.target.value)}>
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
      <span className="wx-miniselect__chev">
        <Icon name="chevronDown" size={12} strokeWidth={2.2} />
      </span>
    </span>
  );
}

/* ---------------- 通用 tab（14） ---------------- */
function GeneralPane() {
  const [autoTranslate, setAutoTranslate] = useState(false);
  const [readOnlyFiles, setReadOnlyFiles] = useState(true);
  const [webHistory, setWebHistory] = useState(true);
  const [language, setLanguage] = useState("system");
  const [translateTo, setTranslateTo] = useState("current");

  return (
    <div>
      <SectionTitle>界面与显示</SectionTitle>
      <SettingRow name="外观" control={<AppearanceControl />} />
      <SettingRow name="字体大小" control={<FontSlider />} />
      <SettingRow
        name="语言"
        control={
          <MiniSelect
            value={language}
            width={132}
            ariaLabel="界面语言"
            options={[
              { value: "system", label: "跟随系统" },
              { value: "zh-CN", label: "简体中文" },
              { value: "en-US", label: "English" },
            ]}
            onChange={setLanguage}
          />
        }
      />
      <SettingRow
        name="将文字翻译为"
        desc="在聊天、网页及图片中使用翻译功能时，文字会被翻译为所选语言。"
        control={
          <MiniSelect
            value={translateTo}
            width={196}
            ariaLabel="翻译目标语言"
            options={[
              { value: "current", label: "当前 WxLike 使用的语言" },
              { value: "zh-CN", label: "简体中文" },
              { value: "en-US", label: "English" },
              { value: "ja-JP", label: "日本語" },
            ]}
            onChange={setTranslateTo}
          />
        }
      />
      <SettingRow
        name="自动翻译聊天中收到的消息"
        desc="开启后，所有聊天收到的消息会被自动翻译。"
        control={<Switch checked={autoTranslate} onChange={setAutoTranslate} label="自动翻译聊天消息" />}
      />

      <SectionTitle>功能</SectionTitle>
      <SettingRow
        name="以只读的方式打开聊天中的文件"
        desc="开启后，可保护聊天中的文件不被修改。"
        control={<Switch checked={readOnlyFiles} onChange={setReadOnlyFiles} label="只读打开聊天文件" />}
      />
      <div className="wx-setting-last">
        <SettingRow
          name="显示网络搜索历史"
          control={<Switch checked={webHistory} onChange={setWebHistory} label="显示网络搜索历史" />}
        />
      </div>
    </div>
  );
}

/* ---------------- 快捷键 tab（15） ---------------- */
function KeyCap({
  children,
  accent = false,
  clearable = false,
  onClear,
}: {
  children: React.ReactNode;
  accent?: boolean;
  clearable?: boolean;
  onClear?: () => void;
}) {
  return (
    <span className="wx-keycap">
      <kbd>{children}</kbd>
      {clearable && (
        <button type="button" className="wx-keycap__x" aria-label="清除快捷键" onClick={onClear}>
          <Icon name="close" size={11} strokeWidth={2.2} />
        </button>
      )}
      {accent && (
        <span className="wx-keycap__chev">
          <Icon name="chevronDown" size={12} strokeWidth={2.4} />
        </span>
      )}
    </span>
  );
}

/** Windows 键位串 → macOS 展示符号（仅 isMac 时调用；键位排布/行高不变，只换文本）。
 *  已知动作统一取 MENU_LABELS，其余组合用 modKey/modKeyAlt 常量替换，不手写 Ctrl/Alt。 */
function macCombo(win: string): string {
  return win
    .replace(/Ctrl\+Win\+Shift/g, `${modKey}⌃⇧`)
    .replace(/Ctrl\+Win/g, `${modKey}⌃`)
    .replace(/Ctrl\+Alt\+W/g, `${modKey}${modKeyAlt}W`)
    .replace(/Ctrl\+L/g, `${modKey}L`)
    .replace(/Alt\+A/g, `${modKeyAlt}A`)
    .replace(/Ctrl/g, modKey)
    .replace(/Alt/g, modKeyAlt)
    .replace(/Win/g, "⌃")
    .replace(/Shift/g, "⇧")
    .replace(/Enter/g, MENU_LABELS.send);
}

function ShortcutsPane() {
  const toast = useToast();
  const [scope, setScope] = useState("chat");
  const clear = () => toast("演示态：快捷键可在设置中自定义");
  const k = (win: string) => (isMac ? macCombo(win) : win);

  return (
    <div>
      <div className="wx-scrow">
        <div className="wx-scrow__label">发送消息</div>
        <div className="wx-scrow__ctrl">
          <KeyCap accent>{MENU_LABELS.send}</KeyCap>
        </div>
      </div>

      <div className="wx-scrow">
        <div className="wx-scrow__label">发语音消息</div>
        <div className="wx-scrow__ctrl">
          <span className="wx-scrow__hold">按住</span>
          <KeyCap clearable onClear={clear}>
            {isMac ? `右 ${modKeyAlt}` : "右 Alt"}
          </KeyCap>
        </div>
      </div>

      <div className="wx-scrow">
        <div className="wx-scrow__label">语音输入文字</div>
        <div className="wx-scrow__ctrl" style={{ flexDirection: "column", alignItems: "flex-end", gap: 6 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <span className="wx-scrow__hold">按住</span>
            <KeyCap clearable onClear={clear}>
              {k("Ctrl+Win")}
            </KeyCap>
          </div>
          <div className="wx-scrow__sub" style={{ marginTop: 0 }}>
            <span className="wx-scrow__subhint">按下开始，再按结束</span>
            <KeyCap clearable onClear={clear}>
              {k("Ctrl+Win+Shift")}
            </KeyCap>
          </div>
        </div>
      </div>

      <div className="wx-scrow">
        <div className="wx-scrow__label">截图</div>
        <div className="wx-scrow__ctrl">
          <KeyCap clearable onClear={clear}>
            {k("Alt+A")}
          </KeyCap>
        </div>
      </div>

      <div className="wx-scrow">
        <div className="wx-scrow__label">锁定</div>
        <div className="wx-scrow__ctrl">
          <KeyCap clearable onClear={clear}>
            {k("Ctrl+L")}
          </KeyCap>
        </div>
      </div>

      <div className="wx-scrow">
        <div className="wx-scrow__label">显示/隐藏窗口</div>
        <div className="wx-scrow__ctrl">
          <KeyCap clearable onClear={clear}>
            {k("Ctrl+Alt+W")}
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
            onChange={setScope}
          />
        </div>
      </div>

      <div className="wx-scrow__footer">
        <Btn onClick={() => toast("已恢复默认快捷键（演示态）")}>恢复默认设置</Btn>
      </div>
    </div>
  );
}

/* ---------------- 账号与存储 ---------------- */
function AccountPane() {
  const toast = useToast();
  return (
    <div>
      <div className="wx-storage-head">
        <Avatar name="Bear" size={48} radius={8} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <div style={{ fontSize: 15, fontWeight: 600 }}>Bear</div>
          <div className="wx-tiny" style={{ marginTop: 2 }}>
            WxLike 账号 · 本地演示数据
          </div>
        </div>
        <Btn size="sm" onClick={() => toast("演示态：账号资料编辑未接入")}>
          编辑资料
        </Btn>
      </div>

      <SectionTitle>存储空间</SectionTitle>
      <div className="wx-storage-bar">
        <i />
      </div>
      <div className="wx-storage-meta">
        <span>已使用 72.0M</span>
        <span>剩余 1.9G</span>
      </div>
      <div style={{ display: "flex", gap: 8, marginTop: 14 }}>
        <Btn size="sm" onClick={() => toast("演示态：缓存清理未执行")}>
          清理缓存
        </Btn>
        <Btn size="sm" onClick={() => toast("演示态：存储位置更改未接入")}>
          更改存储位置
        </Btn>
      </div>
    </div>
  );
}

/* ---------------- 通知 ---------------- */
function NotifyPane() {
  const [msg, setMsg] = useState(true);
  const [sound, setSound] = useState(true);
  const [desktop, setDesktop] = useState(true);
  const [vibrate, setVibrate] = useState(false);
  const [dnd, setDnd] = useState(false);
  return (
    <div>
      <SectionTitle>消息通知</SectionTitle>
      <SettingRow name="新消息通知" desc="接收聊天与群聊的新消息提醒" control={<Switch checked={msg} onChange={setMsg} label="新消息通知" />} />
      <SettingRow name="消息提示音" control={<Switch checked={sound} onChange={setSound} label="消息提示音" />} />
      <SettingRow name="桌面通知弹层" desc="在桌面右下角显示系统通知卡片" control={<Switch checked={desktop} onChange={setDesktop} label="桌面通知弹层" />} />
      <SettingRow name="震动提醒" control={<Switch checked={vibrate} onChange={setVibrate} label="震动提醒" />} />
      <SettingRow name="免打扰时段" desc="22:00 – 08:00 仅保留红点，不弹出通知" control={<Switch checked={dnd} onChange={setDnd} label="免打扰时段" />} />
    </div>
  );
}

/* ---------------- 插件 ---------------- */
const PLUGINS = [
  { name: "截图增强", desc: "区域截图、标注与贴图，快捷键 Alt+A", icon: "scissors" },
  { name: "快捷回复", desc: "常用语一键发送，支持变量插入", icon: "chat" },
  { name: "翻译助手", desc: "聊天消息与图片文字翻译", icon: "article" },
  { name: "文件传输", desc: "跨设备文件传输与断点续传", icon: "folder" },
];

function PluginsPane() {
  const [on, setOn] = useState<Record<string, boolean>>({ 截图增强: true, 快捷回复: true, 翻译助手: false, 文件传输: true });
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
          <Switch checked={Boolean(on[p.name])} onChange={(v) => setOn((s) => ({ ...s, [p.name]: v }))} label={p.name} />
        </div>
      ))}
    </div>
  );
}

/* ---------------- 关于 ---------------- */
function AboutPane() {
  const toast = useToast();
  return (
    <div className="wx-about">
      <div className="wx-about__logo">
        <Icon name="chat" size={34} />
      </div>
      <div className="wx-about__name">WxLike {isMac ? "macOS" : "Windows"} 客户端</div>
      <div className="wx-about__ver">v0.3.0-{isMac ? "mac" : "win"} · 演示构建</div>
      <div className="wx-about__meta">
        React 19 + Vite + Tauri 2
        <br />
        本界面为本地演示态，不连接真实服务
      </div>
      <div style={{ marginTop: 18 }}>
        <Btn size="sm" onClick={() => toast("当前已是最新演示版本")}>
          检查更新
        </Btn>
      </div>
    </div>
  );
}

/* ---------------- 弹窗主体 ---------------- */
export function SettingsContent({ tab }: { tab?: string }) {
  const [active, setActive] = useState<string>(tab && TABS.some((t) => t.id === tab) ? tab : "general");

  useEffect(() => {
    if (tab && TABS.some((t) => t.id === tab)) setActive(tab);
  }, [tab]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") go("/chats");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const close = () => go("/chats");

  // 内容只写一份：Windows 走居中 Modal，macOS 走窗口顶部 sheet（仅换容器与动效）。
  const modalBody = (
    <div className="wx-setmodal__body">
      <nav className="wx-setnav" aria-label="设置分类">
        {TABS.map((t) => (
          <button
            key={t.id}
            type="button"
            className="wx-setnav__item"
            aria-selected={active === t.id}
            onClick={() => setActive(t.id)}
          >
            <Icon name={t.icon} size={17} strokeWidth={1.7} />
            {t.label}
          </button>
        ))}
      </nav>
      <div className="wx-setpane">
        <button type="button" className="wx-setclose" aria-label="关闭设置" title="关闭" data-mac-default onClick={close}>
          <Icon name="close" size={17} />
        </button>
        {active === "account" && <AccountPane />}
        {active === "general" && <GeneralPane />}
        {active === "shortcuts" && <ShortcutsPane />}
        {active === "notify" && <NotifyPane />}
        {active === "plugins" && <PluginsPane />}
        {active === "about" && <AboutPane />}
      </div>
    </div>
  );

  return createPortal(
    isMac ? (
      <MacSheet
        open
        onClose={close}
        width={720}
        height={660}
        className="wx-setmodal"
        defaultAction={close}
        ariaLabel="设置"
      >
        {modalBody}
      </MacSheet>
    ) : (
      <Modal open onClose={close} width={760} height={660} className="wx-setmodal" closeIcon={false}>
        {modalBody}
      </Modal>
    ),
    document.body,
  );
}
