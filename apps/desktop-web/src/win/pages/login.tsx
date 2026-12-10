import { useState } from "react";
import { Icon } from "../icons";
import { IconButton } from "../ui";
import { go } from "../router";
import { winControl } from "../bridge";
import { isMac } from "../platform";
import { MacSheet } from "../macos/MacSheet";
import { isDemoMode } from "../demo";
import { RealLoginContent } from "./login/real-login";

/**
 * G5 登录页组（参考 04 扫码等待 / 35 需手机确认 / 01-03 手机端确认卡）。
 * - waiting：独立无边框窗口，居中二维码占位卡 + “扫码登录” + 底部协议。
 * - confirm：深色确认态，二维码变暗遮罩 + 手机确认提示。
 * - phone-confirm / phone-reminder / phone-success：400 逻辑宽手机端确认卡。
 * 二维码为确定性装饰占位矩阵，不编码任何数据，不可扫描。
 */

const LOGIN_CSS = `
.wx-lg-root{height:100vh;display:flex;align-items:center;justify-content:center;background:var(--wx-bg-app);padding:24px;}
.wx-lg-card{position:relative;width:380px;max-width:100%;background:var(--wx-bg-card);border:1px solid var(--wx-border-divider);border-radius:12px;box-shadow:var(--wx-shadow-modal);padding:26px 28px 22px;display:flex;flex-direction:column;align-items:center;}
.wx-lg-card--dark{background:var(--wx-bg-modal);}
.wx-lg-topbtns{position:absolute;top:8px;right:8px;display:flex;gap:2px;z-index:2;}
.wx-lg-qr{position:relative;width:200px;height:200px;background:#fff;border-radius:12px;padding:12px;box-sizing:border-box;flex:0 0 auto;}
.wx-lg-qr-grid{display:grid;grid-template-columns:repeat(21,1fr);grid-template-rows:repeat(21,1fr);width:100%;height:100%;}
.wx-lg-qr-cell{background:transparent;}
.wx-lg-qr-cell.on{background:#1a1a1a;}
.wx-lg-finder{position:absolute;width:33.333%;height:33.333%;pointer-events:none;}
.wx-lg-finder__outer{position:absolute;inset:0;background:#1a1a1a;border-radius:4px;}
.wx-lg-finder__inner{position:absolute;inset:14%;background:#fff;border-radius:2px;}
.wx-lg-finder__core{position:absolute;inset:30%;background:#1a1a1a;border-radius:2px;}
.wx-lg-qr-dim{position:absolute;inset:0;border-radius:12px;background:rgba(0,0,0,.58);display:flex;align-items:center;justify-content:center;color:#fff;}
.wx-lg-title{font-size:20px;font-weight:600;margin:18px 0 6px;color:var(--wx-text-primary);}
.wx-lg-title--brand{color:var(--wx-brand);}
.wx-lg-sub{font-size:12px;color:var(--wx-text-secondary);text-align:center;line-height:18px;}
.wx-lg-agree{display:flex;align-items:flex-start;gap:8px;margin-top:18px;font-size:12px;color:var(--wx-text-secondary);line-height:18px;}
.wx-lg-check{flex:0 0 auto;width:15px;height:15px;margin-top:1px;border-radius:3px;border:1px solid var(--wx-border-strong);background:var(--wx-bg-card);display:grid;place-items:center;cursor:pointer;padding:0;color:#fff;}
.wx-lg-check.is-on{background:var(--wx-brand);border-color:var(--wx-brand);}
.wx-lg-link{color:var(--wx-text-link);cursor:pointer;}
.wx-lg-btn{width:100%;height:44px;border-radius:8px;border:0;font-size:16px;font-family:inherit;cursor:pointer;display:inline-flex;align-items:center;justify-content:center;gap:8px;}
.wx-lg-btn--primary{background:var(--wx-brand);color:#fff;font-weight:500;}
.wx-lg-btn--primary:hover{background:var(--wx-brand-hover);}
.wx-lg-btn--primary:active{background:var(--wx-brand-pressed);}
.wx-lg-btn--soft{background:var(--wx-bg-input-plain);color:var(--wx-text-primary);}
.wx-lg-btn--soft:hover{background:var(--wx-bg-hover);}
.wx-lg-btn--warn{background:var(--wx-bg-input-plain);color:var(--wx-warning);font-weight:500;}
.wx-lg-btn--warn:hover{background:var(--wx-bg-hover);}
.wx-lg-textbtn{background:transparent;border:0;color:var(--wx-text-link);font-size:15px;font-family:inherit;padding:10px 16px;cursor:pointer;}
.wx-lg-textbtn:hover{color:var(--wx-brand);}
.wx-lg-phone{height:100vh;max-width:400px;width:100%;margin:0 auto;display:flex;flex-direction:column;background:var(--wx-bg-card);position:relative;overflow:hidden;}
.wx-lg-phone--gray{background:var(--wx-bg-app);}
.wx-lg-statusbar{height:34px;flex:0 0 34px;display:flex;align-items:center;justify-content:space-between;padding:0 18px;font-size:13px;font-weight:600;color:var(--wx-text-primary);position:relative;}
.wx-lg-status-center{position:absolute;left:50%;top:3px;transform:translateX(-50%);display:flex;align-items:center;gap:5px;background:#111;border-radius:14px;padding:4px 13px;color:#ffb300;font-size:12px;font-weight:600;white-space:nowrap;}
.wx-lg-status-right{display:flex;align-items:center;gap:5px;}
.wx-lg-signal{display:inline-flex;align-items:flex-end;gap:2px;height:11px;}
.wx-lg-signal i{width:3px;background:currentColor;border-radius:1px;display:block;}
.wx-lg-battery{display:inline-flex;align-items:center;gap:2px;}
.wx-lg-battery__box{width:22px;height:11px;border:1px solid currentColor;border-radius:3px;position:relative;padding:1px;box-sizing:border-box;}
.wx-lg-battery__fill{display:block;height:100%;width:72%;background:currentColor;border-radius:1px;}
.wx-lg-battery__tip{width:2px;height:5px;background:currentColor;border-radius:0 1px 1px 0;}
.wx-lg-nav{height:48px;flex:0 0 48px;position:relative;display:flex;align-items:center;justify-content:center;font-size:17px;font-weight:600;color:var(--wx-text-primary);}
.wx-lg-nav__left{position:absolute;left:10px;top:50%;transform:translateY(-50%);width:34px;height:34px;border:0;background:transparent;color:var(--wx-text-primary);display:grid;place-items:center;cursor:pointer;border-radius:6px;}
.wx-lg-nav__left:hover{background:var(--wx-bg-hover);}
.wx-lg-nav__right{position:absolute;right:14px;top:50%;transform:translateY(-50%);width:24px;height:24px;border:1.5px solid var(--wx-text-primary);border-radius:50%;background:transparent;color:var(--wx-text-primary);font-size:14px;font-weight:600;display:grid;place-items:center;cursor:pointer;padding:0;}
.wx-lg-phone-body{flex:1;min-height:0;display:flex;flex-direction:column;padding:12px 16px 16px;}
.wx-lg-phone-body--plain{padding:26px 30px 22px;align-items:center;}
.wx-lg-phone-card{flex:1;min-height:0;background:var(--wx-bg-card);border-radius:12px;padding:26px 24px 22px;display:flex;flex-direction:column;align-items:center;}
.wx-lg-warn{color:var(--wx-danger);font-size:13px;line-height:21px;text-align:center;}
.wx-lg-import{display:flex;align-items:center;gap:8px;font-size:13px;color:var(--wx-text-secondary);margin-bottom:16px;}
.wx-lg-info-row{width:100%;display:flex;align-items:center;justify-content:space-between;padding:13px 2px;font-size:15px;}
.wx-lg-info-row .k{color:var(--wx-text-secondary);}
.wx-lg-info-row .v{color:var(--wx-text-primary);}
.wx-lg-circle{width:72px;height:72px;border-radius:50%;display:grid;place-items:center;flex:0 0 auto;}
.wx-lg-circle--warn{background:var(--wx-warning);color:#fff;font-size:40px;font-weight:700;}
.wx-lg-circle--ok{background:var(--wx-brand);color:#fff;}
.wx-lg-hometab{height:18px;flex:0 0 18px;display:flex;align-items:flex-end;justify-content:center;padding-bottom:6px;}
.wx-lg-hometab i{width:134px;height:5px;border-radius:3px;background:var(--wx-text-tertiary);opacity:.55;display:block;}
`;

/* 确定性装饰矩阵（非真实二维码，不编码数据） */
const QR_CELLS: boolean[] = (() => {
  let seed = 12345;
  const arr: boolean[] = [];
  for (let i = 0; i < 21 * 21; i++) {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff;
    arr.push((seed >>> 16) % 100 < 45);
  }
  return arr;
})();

function FakeQr({ dimmed = false }: { dimmed?: boolean }) {
  return (
    <div className="wx-lg-qr" role="img" aria-label="二维码占位方块（非真实可扫二维码）">
      <div className="wx-lg-qr-grid">
        {QR_CELLS.map((on, i) => (
          <span key={i} className={"wx-lg-qr-cell" + (on ? " on" : "")} />
        ))}
      </div>
      <span className="wx-lg-finder" style={{ left: "2%", top: "2%" }}>
        <span className="wx-lg-finder__outer" />
        <span className="wx-lg-finder__inner" />
        <span className="wx-lg-finder__core" />
      </span>
      <span className="wx-lg-finder" style={{ right: "2%", top: "2%" }}>
        <span className="wx-lg-finder__outer" />
        <span className="wx-lg-finder__inner" />
        <span className="wx-lg-finder__core" />
      </span>
      <span className="wx-lg-finder" style={{ left: "2%", bottom: "2%" }}>
        <span className="wx-lg-finder__outer" />
        <span className="wx-lg-finder__inner" />
        <span className="wx-lg-finder__core" />
      </span>
      {dimmed && (
        <div className="wx-lg-qr-dim">
          <Icon name="phone" size={42} strokeWidth={1.4} />
        </div>
      )}
    </div>
  );
}

function CardTopButtons() {
  return (
    <div className="wx-lg-topbtns">
      <IconButton icon="gear" label="登录设置" size={17} onClick={() => undefined} />
      <IconButton icon="close" label="关闭" size={17} onClick={() => void winControl("close")} />
    </div>
  );
}

/* ---------------- 04 扫码等待（浅色） ---------------- */
function WaitingLogin() {
  const [agreed, setAgreed] = useState(true);
  return (
    <div className="wx-lg-root" data-tauri-drag-region>
      <div className="wx-lg-card" data-tauri-drag-region="false">
        <CardTopButtons />
        <FakeQr />
        <div className="wx-lg-title wx-lg-title--brand">扫码登录</div>
        <div className="wx-lg-sub">请使用 WxLike 手机端扫描二维码登录</div>
        <div className="wx-lg-agree">
          <button
            type="button"
            className={"wx-lg-check" + (agreed ? " is-on" : "")}
            aria-pressed={agreed}
            aria-label="同意协议"
            onClick={() => setAgreed(!agreed)}
          >
            {agreed && <Icon name="check" size={11} strokeWidth={2.6} />}
          </button>
          <span>
            我已阅读并同意
            <span className="wx-lg-link">《用户协议》</span>与
            <span className="wx-lg-link">《隐私政策》</span>
          </span>
        </div>
        <div className="wx-lg-sub" style={{ marginTop: 10 }}>
          二维码 2 分钟内有效，过期请刷新
        </div>
      </div>
    </div>
  );
}

/* ---------------- 35 需手机确认（深色） ---------------- */
function ConfirmLogin() {
  return (
    <div className="wx-lg-root" style={{ background: "var(--wx-bg-app)" }} data-tauri-drag-region>
      <div className="wx-lg-card wx-lg-card--dark" style={{ minHeight: 520 }} data-tauri-drag-region="false">
        <CardTopButtons />
        <FakeQr dimmed />
        <div className="wx-lg-title">需在手机上完成登录</div>
        <div className="wx-lg-sub" style={{ maxWidth: 280 }}>
          请在手机上确认本次登录请求，确认后即可在桌面端登录
        </div>
        <div style={{ flex: 1 }} />
        <button type="button" className="wx-lg-textbtn" onClick={() => go("/login?state=waiting")}>
          取消
        </button>
      </div>
    </div>
  );
}

/* ---------------- 手机端外壳（01-03） ---------------- */
function PhoneStatusBar() {
  return (
    <div className="wx-lg-statusbar" data-tauri-drag-region>
      <span>13:22</span>
      <span className="wx-lg-status-center">
        <Icon name="info" size={13} strokeWidth={2.2} />
        安全提醒
      </span>
      <span className="wx-lg-status-right">
        <span className="wx-lg-signal">
          <i style={{ height: 4 }} />
          <i style={{ height: 6 }} />
          <i style={{ height: 8 }} />
          <i style={{ height: 10 }} />
        </span>
        <span style={{ fontSize: 10 }}>5G</span>
        <span className="wx-lg-battery">
          <span className="wx-lg-battery__box">
            <i className="wx-lg-battery__fill" />
          </span>
          <span className="wx-lg-battery__tip" />
        </span>
      </span>
    </div>
  );
}

function PhoneNav({ title, help = false }: { title: string; help?: boolean }) {
  return (
    <div className="wx-lg-nav">
      <button type="button" className="wx-lg-nav__left" aria-label="关闭" onClick={() => go("/login?state=waiting")}>
        <Icon name="close" size={22} strokeWidth={1.8} />
      </button>
      {title}
      {help && (
        <button type="button" className="wx-lg-nav__right" aria-label="帮助">
          ?
        </button>
      )}
    </div>
  );
}

function HomeIndicator() {
  return (
    <div className="wx-lg-hometab">
      <i />
    </div>
  );
}

/* ---------------- 01 手机登录确认 ---------------- */
function PhoneConfirm() {
  return (
    <div className="wx-lg-phone wx-lg-phone--gray">
      <PhoneStatusBar />
      <PhoneNav title="登录确认" help />
      <div className="wx-lg-phone-body">
        <div className="wx-lg-phone-card">
          <Icon name="monitor" size={62} strokeWidth={1.1} />
          <div className="wx-lg-title" style={{ margin: "20px 0 14px" }}>
            登录桌面电脑
          </div>
          <div className="wx-lg-warn">
            你的 WxLike 账号正请求在一台新的桌面设备上登录，请确认该设备在你身边并且是你本人操作；非本人登录可能导致账号或资金被盗。
          </div>
          <div style={{ flex: 1 }} />
          <div className="wx-lg-import">
            <Icon name="checkCircle" size={20} style={{ color: "var(--wx-brand)" }} />
            从这台手机导入最近的聊天记录
          </div>
          <button type="button" className="wx-lg-btn wx-lg-btn--primary" onClick={() => go("/login?state=phone-success")}>
            登录
          </button>
          <button type="button" className="wx-lg-textbtn" style={{ marginTop: 12 }} onClick={() => go("/login?state=waiting")}>
            取消登录
          </button>
        </div>
      </div>
      <HomeIndicator />
    </div>
  );
}

/* ---------------- 02 新设备登录提醒 ---------------- */
function PhoneReminder() {
  return (
    <div className="wx-lg-phone">
      <PhoneStatusBar />
      <PhoneNav title="" />
      <div className="wx-lg-phone-body wx-lg-phone-body--plain">
        <div className="wx-lg-circle wx-lg-circle--warn">!</div>
        <div className="wx-lg-title" style={{ margin: "22px 0 16px" }}>
          新设备登录提醒
        </div>
        <div style={{ fontSize: 14, lineHeight: "24px", textAlign: "center", color: "var(--wx-text-primary)" }}>
          登录后可在该设备使用聊天、朋友圈和通讯录等功能。该设备不在身边或不是本人登录，可能会导致账号或资金被盗。
        </div>
        <div style={{ width: "100%", height: 1, background: "var(--wx-border-divider)", margin: "22px 0 6px" }} />
        <div className="wx-lg-info-row">
          <span className="k">登录地点</span>
          <span className="v">未知</span>
        </div>
        <div className="wx-lg-info-row">
          <span className="k">登录设备</span>
          <span className="v">Windows</span>
        </div>
        <div className="wx-lg-info-row">
          <span className="k">设备名称</span>
          <span className="v">BEAR</span>
        </div>
        <div style={{ flex: 1 }} />
        <button type="button" className="wx-lg-btn wx-lg-btn--warn" onClick={() => go("/login?state=phone-confirm")}>
          继续登录
        </button>
        <button type="button" className="wx-lg-textbtn" style={{ marginTop: 12 }} onClick={() => go("/login?state=waiting")}>
          取消登录
        </button>
      </div>
      <HomeIndicator />
    </div>
  );
}

/* ---------------- 03 验证已通过 ---------------- */
function PhoneSuccess() {
  return (
    <div className="wx-lg-phone">
      <PhoneStatusBar />
      <PhoneNav title="" />
      <div className="wx-lg-phone-body wx-lg-phone-body--plain">
        <div className="wx-lg-circle wx-lg-circle--ok">
          <Icon name="check" size={40} strokeWidth={2.6} />
        </div>
        <div className="wx-lg-title" style={{ margin: "24px 0 12px" }}>
          验证已通过
        </div>
        <div className="wx-lg-sub" style={{ fontSize: 14, lineHeight: "22px" }}>
          现在你可以在新设备上使用 WxLike 了
        </div>
        <div style={{ flex: 1 }} />
        <button type="button" className="wx-lg-btn wx-lg-btn--soft" onClick={() => go("/chats")}>
          确定
        </button>
      </div>
      <HomeIndicator />
    </div>
  );
}

/* ---------------- 演示态入口（?demo=1 / 宿主注入 / localStorage） ----------------
 * 保留 Wave 1 基线五态（waiting / confirm / phone-confirm / phone-reminder /
 * phone-success）的 fixture 预览，DOM 与 class 名与历史完全一致；
 * 演示态不调用任何真实 action（RealLoginContent 才接 DesktopAppService）。
 */
function DemoLoginContent({ state }: { state?: string }) {
  const s = state ?? "waiting";
  const known = ["waiting", "confirm", "phone-confirm", "phone-reminder", "phone-success"];
  const node = (
    <>
      <style>{LOGIN_CSS}</style>
      {s === "waiting" && <WaitingLogin />}
      {s === "confirm" && <ConfirmLogin />}
      {s === "phone-confirm" && <PhoneConfirm />}
      {s === "phone-reminder" && <PhoneReminder />}
      {s === "phone-success" && <PhoneSuccess />}
      {!known.includes(s) && <WaitingLogin />}
    </>
  );

  if (!isMac) return node;

  // macOS：登录五态统一为窗口顶部 sheet；Esc/Cmd+. 取消，Return 触发各态默认动作。
  let onClose: () => void;
  let defaultAction: (() => void) | undefined;
  if (s === "waiting") {
    onClose = () => void winControl("close");
  } else if (s === "confirm") {
    // 34 需手机确认：取消回到扫码等待；Return 等价于演示态「确认」进入手机验证通过。
    onClose = () => go("/login?state=waiting");
    defaultAction = () => go("/login?state=phone-success");
  } else if (s === "phone-confirm") {
    onClose = () => go("/login?state=waiting");
    defaultAction = () => go("/login?state=phone-success");
  } else if (s === "phone-reminder") {
    onClose = () => go("/login?state=waiting");
    defaultAction = () => go("/login?state=phone-confirm");
  } else {
    // phone-success：确定进入主界面。
    onClose = () => go("/chats");
    defaultAction = () => go("/chats");
  }

  return (
    <MacSheet open onClose={onClose} className="wx-lg-sheet" ariaLabel="登录" defaultAction={defaultAction}>
      {node}
    </MacSheet>
  );
}

/* ---------------- 入口：演示态 fixture 预览 / 真实态 DesktopAppService ---------------- */
export function LoginContent({ state }: { state?: string }) {
  if (isDemoMode()) {
    return <DemoLoginContent state={state} />;
  }
  return <RealLoginContent state={state} />;
}
