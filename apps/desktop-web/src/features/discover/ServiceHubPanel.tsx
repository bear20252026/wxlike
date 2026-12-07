/**
 * G07-05/06/07 出行 / 酒店 / 电影 / 医疗 / 缴费 / 公益 / 购物 / 游戏入口。
 *
 * 入口只做路由与前置权限提示：
 * - service 类 → services.* 动作（报价/下单/预订/缴费），无供应商时桥回
 *   NOT_IMPLEMENTED / 501，面板显示真实原因，不放假报价、假票、假号源；
 * - mini 类（游戏/应用）→ 借用 G08 mini.* 动作，缺失小程序运行时时明确指向
 *   G08，G07 不重复实现运行时；
 * - 外链统一经 checkExternalDeepLink 白名单校验（桥侧二次校验）。
 * 前端权限提示不是安全边界，最终鉴权以桥/服务端为准。
 */

import { useState } from "react";
import {
  APP_ROUTES,
  discoverCall,
  discoverErrorText,
  resolveAppRoute,
  type AppRouteTarget,
} from "./actions";

export function ServiceHubPanel() {
  // 仅作前端路由预览开关：实际能否启动以 core_dispatch 回执为准（桥未注册即报错）。
  const [miniRuntimeReady, setMiniRuntimeReady] = useState(false);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function openTarget(target: AppRouteTarget) {
    setError(null);
    setResult(null);
    setActiveKey(target.key);
    const resolution = resolveAppRoute(target, {
      miniRuntimeReady,
      externalAllowlist: ["example.com"],
    });
    if (!resolution.ok) {
      setError(resolution.reason ?? "路由被阻止");
      return;
    }
    if (resolution.url) {
      // 外链：不直接 window.open 敏感跳转；交给平台 openExternal（经桥白名单复核）。
      setResult(`已通过白名单校验的安全深链：${resolution.url}（请在桥侧二次确认后打开）`);
      return;
    }
    if (!resolution.action) {
      setError("路由未解析出动作");
      return;
    }
    setBusy(true);
    try {
      const data = await discoverCall<Record<string, unknown>>(
        resolution.action,
        resolution.params ?? { route_key: target.key },
      );
      setResult(JSON.stringify(data, null, 2));
    } catch (err) {
      setError(discoverErrorText(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="g07-panel" data-testid="g07-service-hub">
      <h3>出行 · 生活 · 购物 · 游戏</h3>
      <p className="g07-hint">
        所有入口走真实服务动作；未接供应商/未注册桥时显示真实原因，不展示假报价或假票。
        游戏与小程序运行时由 G08 承接。
      </p>

      <label className="g07-check">
        <input
          type="checkbox"
          data-testid="g07-mini-runtime-ready"
          checked={miniRuntimeReady}
          onChange={(e) => setMiniRuntimeReady(e.target.checked)}
        />
        前端路由预览：G08 小程序运行时已注册就绪（实际以 core_dispatch 回执为准）
      </label>

      <div className="g07-tile-grid" data-testid="g07-route-grid">
        {APP_ROUTES.map((target) => (
          <button
            key={target.key}
            type="button"
            className="g07-tile"
            data-testid={`g07-route-${target.key}`}
            data-kind={target.kind}
            onClick={() => void openTarget(target)}
            disabled={busy}
          >
            <span className="g07-tile-label">{target.label}</span>
            <span className="g07-tile-hint">{target.hint}</span>
          </button>
        ))}
      </div>

      {activeKey ? (
        <p className="g07-active" data-testid="g07-active-route">
          当前入口：{activeKey}
        </p>
      ) : null}
      {error ? (
        <div role="alert" data-testid="g07-hub-error" className="g07-error">
          {error}
        </div>
      ) : null}
      {result ? (
        <pre data-testid="g07-hub-result" className="g07-result">
          {result}
        </pre>
      ) : null}
    </section>
  );
}
