/**
 * 真实态登录/锁屏样式（仅非演示态注入）。
 * 演示态的视觉完全由 login.tsx 内既有的 LOGIN_CSS + 原 class 名承担，
 * 本文件的 class 一律 `wx-lgr-` 前缀，避免污染演示基线。
 */
export const REAL_LOGIN_CSS = `
.wx-lgr-root{position:relative;height:100vh;display:flex;align-items:center;justify-content:center;background:var(--wx-bg-app);padding:24px;box-sizing:border-box;}
/* 紧凑登录窗顶部可拖拽条（Windows decorations:false 无原生标题栏）；macOS 加高避让 traffic lights。 */
.wx-lgr-drag{position:absolute;top:0;left:0;right:0;height:34px;z-index:1;}
:root[data-wx-platform="macos"] .wx-lgr-drag{height:44px;}
.wx-lgr-card{position:relative;width:380px;max-width:100%;background:var(--wx-bg-card);border:1px solid var(--wx-border-divider);border-radius:12px;box-shadow:var(--wx-shadow-modal);padding:26px 28px 22px;display:flex;flex-direction:column;align-items:center;box-sizing:border-box;}
.wx-lgr-title{font-size:20px;font-weight:600;margin:16px 0 6px;color:var(--wx-text-primary);}
.wx-lgr-title--brand{color:var(--wx-brand);}
.wx-lgr-sub{font-size:12px;color:var(--wx-text-secondary);text-align:center;line-height:18px;}
.wx-lgr-tabs{display:flex;gap:4px;width:100%;margin:4px 0 14px;background:var(--wx-bg-input-plain);border-radius:8px;padding:3px;box-sizing:border-box;}
.wx-lgr-tab{flex:1;height:30px;border:0;border-radius:6px;background:transparent;color:var(--wx-text-secondary);font-size:13px;font-family:inherit;cursor:pointer;}
.wx-lgr-tab[aria-selected="true"]{background:var(--wx-bg-card);color:var(--wx-text-primary);font-weight:600;box-shadow:var(--wx-shadow-modal);}
.wx-lgr-qr{position:relative;width:200px;height:200px;background:#fff;border-radius:12px;padding:12px;box-sizing:border-box;flex:0 0 auto;display:grid;place-items:center;overflow:hidden;}
.wx-lgr-qr img{width:100%;height:100%;object-fit:contain;display:block;}
.wx-lgr-qr__loading{color:#999;font-size:12px;text-align:center;line-height:18px;}
.wx-lgr-qr-dim{position:absolute;inset:0;border-radius:12px;background:rgba(0,0,0,.58);display:flex;flex-direction:column;align-items:center;justify-content:center;gap:10px;color:#fff;font-size:13px;text-align:center;padding:12px;box-sizing:border-box;}
.wx-lgr-countdown{margin-top:10px;font-size:12px;color:var(--wx-text-secondary);}
.wx-lgr-countdown.is-expired{color:var(--wx-danger);}
.wx-lgr-agree{margin-top:14px;font-size:12px;color:var(--wx-text-secondary);line-height:18px;text-align:center;}
.wx-lgr-link{color:var(--wx-text-link);cursor:pointer;}
.wx-lgr-btn{width:100%;height:42px;border-radius:8px;border:0;font-size:15px;font-family:inherit;cursor:pointer;display:inline-flex;align-items:center;justify-content:center;gap:8px;box-sizing:border-box;}
.wx-lgr-btn--primary{background:var(--wx-brand);color:#fff;font-weight:500;}
.wx-lgr-btn--primary:hover{background:var(--wx-brand-hover);}
.wx-lgr-btn--primary:active{background:var(--wx-brand-pressed);}
.wx-lgr-btn--primary:disabled{opacity:.6;cursor:default;}
.wx-lgr-btn--soft{background:var(--wx-bg-input-plain);color:var(--wx-text-primary);}
.wx-lgr-btn--soft:hover{background:var(--wx-bg-hover);}
.wx-lgr-btn--ghost{background:transparent;color:var(--wx-text-link);height:36px;font-size:13px;}
.wx-lgr-btn--ghost:hover{color:var(--wx-brand);}
.wx-lgr-row{display:flex;gap:10px;width:100%;margin-top:12px;}
.wx-lgr-row .wx-lgr-btn{margin-top:0;}
.wx-lgr-field{width:100%;margin-bottom:12px;box-sizing:border-box;}
.wx-lgr-field label{display:block;font-size:12px;color:var(--wx-text-secondary);margin-bottom:6px;}
.wx-lgr-input{width:100%;height:40px;border-radius:8px;border:1px solid var(--wx-border-strong);background:var(--wx-bg-card);color:var(--wx-text-primary);font-size:14px;font-family:inherit;padding:0 12px;box-sizing:border-box;outline:none;}
.wx-lgr-input:focus{border-color:var(--wx-brand);}
.wx-lgr-input[aria-invalid="true"]{border-color:var(--wx-danger);}
.wx-lgr-field__error{margin-top:5px;font-size:12px;color:var(--wx-danger);line-height:16px;}
.wx-lgr-alert{width:100%;border-radius:8px;padding:10px 12px;font-size:12px;line-height:18px;box-sizing:border-box;margin-bottom:12px;display:flex;flex-direction:column;gap:8px;}
.wx-lgr-alert--error{background:color-mix(in srgb,var(--wx-danger) 10%,transparent);color:var(--wx-danger);border:1px solid color-mix(in srgb,var(--wx-danger) 30%,transparent);}
.wx-lgr-alert--notice{background:color-mix(in srgb,var(--wx-warning) 12%,transparent);color:var(--wx-text-primary);border:1px solid color-mix(in srgb,var(--wx-warning) 32%,transparent);}
.wx-lgr-alert__actions{display:flex;gap:8px;}
.wx-lgr-alert__actions .wx-lgr-btn{width:auto;height:30px;padding:0 12px;font-size:12px;}
.wx-lgr-cancelview{display:flex;flex-direction:column;align-items:center;gap:10px;width:100%;padding:8px 0 4px;}
.wx-lgr-cancelview__icon{width:56px;height:56px;border-radius:50%;display:grid;place-items:center;background:var(--wx-bg-input-plain);color:var(--wx-text-secondary);}
.wx-lgr-spinner{width:22px;height:22px;border-radius:50%;border:2px solid var(--wx-border-strong);border-top-color:var(--wx-brand);animation:wx-lgr-spin .8s linear infinite;}
@keyframes wx-lgr-spin{to{transform:rotate(360deg);}}
.wx-lgr-boot{height:100vh;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:14px;background:var(--wx-bg-app);color:var(--wx-text-secondary);font-size:13px;}
.wx-lgr-lock{position:fixed;inset:0;z-index:200;display:flex;align-items:center;justify-content:center;background:color-mix(in srgb,var(--wx-bg-app) 88%,#000);backdrop-filter:blur(18px);padding:24px;box-sizing:border-box;}
.wx-lgr-lock__card{width:340px;max-width:100%;background:var(--wx-bg-card);border:1px solid var(--wx-border-divider);border-radius:14px;box-shadow:var(--wx-shadow-modal);padding:30px 28px 26px;display:flex;flex-direction:column;align-items:center;box-sizing:border-box;}
.wx-lgr-lock__name{margin-top:14px;font-size:17px;font-weight:600;color:var(--wx-text-primary);max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;}
.wx-lgr-lock__hint{margin-top:6px;font-size:12px;color:var(--wx-text-secondary);text-align:center;line-height:18px;margin-bottom:18px;}
.wx-lgr-lock form{width:100%;}
.wx-lgr-lock .wx-lgr-input{margin-bottom:10px;}
.wx-lgr-lock__error{margin-bottom:10px;font-size:12px;color:var(--wx-danger);line-height:17px;text-align:center;}
.wx-lgr-kbdhint{margin-top:14px;font-size:11px;color:var(--wx-text-tertiary);}
`;
