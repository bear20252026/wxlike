import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../icons";
import { Avatar, Btn, Modal, SectionTitle, SettingRow, Switch, useToast } from "../ui";
import { go } from "../router";
import { isMac, modKeyAlt, MENU_LABELS } from "../platform";
import { MacSheet } from "../macos/MacSheet";
import { isDemoMode } from "../demo";
import { useDesktopAppService } from "../service";
import {
  AppearanceControl,
  KeyCap,
  MiniSelect,
  macCombo,
} from "./settings/settings-shared";
import {
  AboutPaneReal,
  AccountPaneReal,
  GeneralPaneReal,
  NotifyPaneReal,
  PluginsPaneReal,
  ShortcutsPaneReal,
} from "./settings/settings-real";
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

/* 外观三态 pill（AppearanceControl）与迷你下拉（MiniSelect）、快捷键键帽（KeyCap）、
   键位转换（macCombo）均抽到 ./settings/settings-shared，演示态/真实态共用。 */

/* ---------------- 字体大小滑杆（演示态本地预览） ---------------- */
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

/* ---------------- 通用 tab（14，演示态 fixture） ---------------- */
function GeneralPaneDemo() {
  const toast = useToast();
  const [autoTranslate, setAutoTranslate] = useState(false);
  const [readOnlyFiles, setReadOnlyFiles] = useState(true);
  const [webHistory, setWebHistory] = useState(true);
  const [language, setLanguage] = useState("system");
  const [translateTo, setTranslateTo] = useState("current");
  // 演示态：本地预览可切换，但任何偏好写操作都不调 action，明确提示不可保存。
  const demoWrite = (label: string) => toast(`演示态不可保存：${label}仅在连接真实服务后生效`);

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
            onChange={(v) => {
              setLanguage(v);
              demoWrite("界面语言");
            }}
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
            onChange={(v) => {
              setTranslateTo(v);
              demoWrite("翻译目标语言");
            }}
          />
        }
      />
      <SettingRow
        name="自动翻译聊天中收到的消息"
        desc="开启后，所有聊天收到的消息会被自动翻译。"
        control={
          <Switch
            checked={autoTranslate}
            onChange={(v) => {
              setAutoTranslate(v);
              demoWrite("自动翻译");
            }}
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
            checked={readOnlyFiles}
            onChange={(v) => {
              setReadOnlyFiles(v);
              demoWrite("只读打开文件");
            }}
            label="只读打开聊天文件"
          />
        }
      />
      <div className="wx-setting-last">
        <SettingRow
          name="显示网络搜索历史"
          control={
            <Switch
              checked={webHistory}
              onChange={(v) => {
                setWebHistory(v);
                demoWrite("网络搜索历史");
              }}
              label="显示网络搜索历史"
            />
          }
        />
      </div>
    </div>
  );
}

/* ---------------- 快捷键 tab（15，演示态 fixture） ---------------- */
function ShortcutsPaneDemo() {
  const toast = useToast();
  const [scope, setScope] = useState("chat");
  const clear = () => toast("演示态不可保存：快捷键自定义仅在连接真实服务后生效");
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
        <Btn onClick={() => toast("演示态不可保存：恢复默认快捷键仅在连接真实服务后生效")}>恢复默认设置</Btn>
      </div>
    </div>
  );
}

/* ---------------- 账号与存储（演示态 fixture） ---------------- */
function AccountPaneDemo() {
  const toast = useToast();
  const demoWrite = (label: string) => toast(`演示态不可保存：${label}仅在连接真实服务后生效`);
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
        <Btn size="sm" onClick={() => demoWrite("账号资料编辑")}>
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
        <Btn size="sm" onClick={() => demoWrite("缓存清理")}>
          清理缓存
        </Btn>
        <Btn size="sm" onClick={() => demoWrite("更改存储位置")}>
          更改存储位置
        </Btn>
      </div>
    </div>
  );
}

/* ---------------- 通知（演示态 fixture） ---------------- */
function NotifyPaneDemo() {
  const toast = useToast();
  const [msg, setMsg] = useState(true);
  const [sound, setSound] = useState(true);
  const [desktop, setDesktop] = useState(true);
  const [vibrate, setVibrate] = useState(false);
  const [dnd, setDnd] = useState(false);
  const demoWrite = (label: string) => toast(`演示态不可保存：${label}仅在连接真实服务后生效`);
  return (
    <div>
      <SectionTitle>消息通知</SectionTitle>
      <SettingRow name="新消息通知" desc="接收聊天与群聊的新消息提醒" control={<Switch checked={msg} onChange={(v) => { setMsg(v); demoWrite("新消息通知"); }} label="新消息通知" />} />
      <SettingRow name="消息提示音" control={<Switch checked={sound} onChange={(v) => { setSound(v); demoWrite("消息提示音"); }} label="消息提示音" />} />
      <SettingRow name="桌面通知弹层" desc="在桌面右下角显示系统通知卡片" control={<Switch checked={desktop} onChange={(v) => { setDesktop(v); demoWrite("桌面通知弹层"); }} label="桌面通知弹层" />} />
      <SettingRow name="震动提醒" control={<Switch checked={vibrate} onChange={(v) => { setVibrate(v); demoWrite("震动提醒"); }} label="震动提醒" />} />
      <SettingRow name="免打扰时段" desc="22:00 – 08:00 仅保留红点，不弹出通知" control={<Switch checked={dnd} onChange={(v) => { setDnd(v); demoWrite("免打扰时段"); }} label="免打扰时段" />} />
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

function PluginsPaneDemo() {
  const toast = useToast();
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
          <Switch
            checked={Boolean(on[p.name])}
            onChange={(v) => {
              setOn((s) => ({ ...s, [p.name]: v }));
              toast(`演示态不可保存：插件「${p.name}」开关仅在连接真实服务后生效`);
            }}
            label={p.name}
          />
        </div>
      ))}
    </div>
  );
}

/* ---------------- 关于（演示态 fixture） ---------------- */
function AboutPaneDemo() {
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
        <Btn size="sm" onClick={() => toast("演示态不可保存：检查更新仅在连接真实服务后生效")}>
          检查更新
        </Btn>
      </div>
    </div>
  );
}

/* ---------------- 演示/真实 分流包装（demo=1 保基线 DOM；否则纯 service） ---------------- */
function GeneralPane() {
  return isDemoMode() ? <GeneralPaneDemo /> : <GeneralPaneReal />;
}
function ShortcutsPane() {
  return isDemoMode() ? <ShortcutsPaneDemo /> : <ShortcutsPaneReal />;
}
function AccountPane() {
  return isDemoMode() ? <AccountPaneDemo /> : <AccountPaneReal />;
}
function NotifyPane() {
  return isDemoMode() ? <NotifyPaneDemo /> : <NotifyPaneReal />;
}
function PluginsPane() {
  return isDemoMode() ? <PluginsPaneDemo /> : <PluginsPaneReal />;
}
function AboutPane() {
  return isDemoMode() ? <AboutPaneDemo /> : <AboutPaneReal />;
}

/* ---------------- 弹窗主体 ---------------- */
export function SettingsContent({ tab }: { tab?: string }) {
  const [active, setActive] = useState<string>(tab && TABS.some((t) => t.id === tab) ? tab : "general");
  const svc = useDesktopAppService();

  useEffect(() => {
    if (tab && TABS.some((t) => t.id === tab)) setActive(tab);
  }, [tab]);

  // 真实态打开设置即读 preferences / 服务器配置；演示态不发任何 action。
  useEffect(() => {
    if (isDemoMode()) return;
    void svc.settings.getPreferences().catch(() => {
      /* 错误由各面板经 useSettings().error 呈现 */
    });
    void svc.settings.getServerConfig().catch(() => {
      /* 同上 */
    });
  }, [svc]);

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
