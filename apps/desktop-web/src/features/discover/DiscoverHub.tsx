/**
 * G07 发现域核心动作入口聚合（core_dispatch 动作面）。
 *
 * 挂在既有 ServicesPage 末尾（shell 路由 #/discover 已挂载 ServicesPage，
 * 本代理无权改 shell/**），以标签页提供：识物/OCR/翻译、附近/摇一摇、
 * 出行生活服务、个人名片码。各面板懒加载动作，挂载时不自动发请求，
 * 避免影响既有 HTTP 切片测试。
 */

import { useState } from "react";
import { VisionPanel } from "./VisionPanel";
import { NearbyPanel } from "./NearbyPanel";
import { ServiceHubPanel } from "./ServiceHubPanel";
import { ContactCardPanel } from "./ContactCardPanel";

type HubTab = "vision" | "nearby" | "hub" | "card";

const TABS: ReadonlyArray<{ key: HubTab; label: string; testid: string }> = [
  { key: "vision", label: "识物 / OCR / 翻译", testid: "g07-tab-vision" },
  { key: "nearby", label: "附近 / 摇一摇", testid: "g07-tab-nearby" },
  { key: "hub", label: "出行 · 生活 · 购物", testid: "g07-tab-hub" },
  { key: "card", label: "名片二维码", testid: "g07-tab-card" },
];

export function DiscoverHub() {
  const [tab, setTab] = useState<HubTab>("vision");
  return (
    <section className="g07-hub" data-testid="discover-hub" aria-label="发现更多能力">
      <h2>更多发现能力（核心动作）</h2>
      <p className="g07-hint">
        以下入口经 core_dispatch 调用 G07 桥动作；桥未注册或供应商未接入时显示真实原因，
        不伪造结果。
      </p>
      <div className="g07-tabs" role="tablist">
        {TABS.map((t) => (
          <button
            key={t.key}
            type="button"
            role="tab"
            aria-selected={tab === t.key}
            data-testid={t.testid}
            className={tab === t.key ? "g07-tab-active" : ""}
            onClick={() => setTab(t.key)}
          >
            {t.label}
          </button>
        ))}
      </div>
      <div className="g07-tab-panel" role="tabpanel">
        {tab === "vision" ? <VisionPanel /> : null}
        {tab === "nearby" ? <NearbyPanel /> : null}
        {tab === "hub" ? <ServiceHubPanel /> : null}
        {tab === "card" ? <ContactCardPanel /> : null}
      </div>
    </section>
  );
}
