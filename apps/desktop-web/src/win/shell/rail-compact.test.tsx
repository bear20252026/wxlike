/**
 * P0 release blocker 回归：紧凑窗口（440×620 / 560-759 / 360-559）Rail 导航可达。
 *
 * 历史缺陷：win.css 在 @media (max-width:759px) 写 .wx-rail{display:none}，
 * 导致紧凑窗（含收藏/聊天/通讯录/设置）整条主导航消失、无法切换页面。
 *
 * 本文件分三层锁定：
 *  1) 组件层：Rail 始终渲染、六个入口可点并改变 hash 路由；AppShell 在 pane=content
 *     （收藏等非聊天页）也不主动隐藏 Rail（rail prop 默认 true）。
 *  2) CSS 源契约：紧凑媒体段不得再 display:none，Rail 固定窄栏宽度且内部可滚动；
 *     ≤559 不得把 .wx-body 改成 column 把 Rail 压成顶栏；macOS 共享样式有可见性锁。
 *  3) 溢出占位：jsdom 不做真实布局（scrollWidth/clientWidth 均为 0），这里仅断言
 *     不出现反向溢出；真实像素测量由 chromium 布局脚本证据（artifacts/agent-reports）补充，
 *     不在此伪造浏览器布局结果。
 */
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import {
  DesktopAppServiceProvider,
  createAppService,
  createCoreClient,
} from "../service";
import { createFakeCore, ok } from "../service/test-utils";
import { ToastProvider } from "../ui";
import { __setDemoModeForTest } from "../demo";
import { AppShell, Rail } from "../shell";

function makeSvc() {
  const fake = createFakeCore(() => ok({}));
  const client = createCoreClient({ core: fake.handle });
  return createAppService({ client });
}

function renderWithProvider(ui: ReactNode) {
  const svc = makeSvc();
  return render(
    <DesktopAppServiceProvider service={svc}>
      <ToastProvider>{ui}</ToastProvider>
    </DesktopAppServiceProvider>,
  );
}

function readCss(rel: string): string {
  return readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");
}

/** 抽取指定 max-width 媒体块的完整文本（按花括号配平）。 */
function mediaBlock(css: string, maxWidth: number): string {
  const re = new RegExp(`@media\\s*\\(max-width:\\s*${maxWidth}px\\)\\s*\\{`);
  const m = re.exec(css);
  if (!m) return "";
  let depth = 1;
  let i = m.index + m[0].length;
  for (; i < css.length; i += 1) {
    if (css[i] === "{") depth += 1;
    else if (css[i] === "}") {
      depth -= 1;
      if (depth === 0) break;
    }
  }
  return css.slice(m.index, i + 1);
}

beforeEach(() => {
  window.location.hash = "#/chats";
  __setDemoModeForTest(false);
});

describe("紧凑 Rail 组件可达性", () => {
  it("Rail 渲染主导航与六个入口，点击通讯录/收藏改变 hash 路由", () => {
    renderWithProvider(<Rail active="chats" />);

    const nav = screen.getByRole("navigation", { name: "主导航" });
    expect(nav).toBeInTheDocument();
    // 头像 + 聊天/通讯录/收藏/发现 + 手机/更多 = 6 个按钮。
    expect(screen.getAllByRole("button")).toHaveLength(6);
    for (const label of ["聊天", "通讯录", "收藏", "发现", "手机", "更多"]) {
      expect(screen.getByRole("button", { name: label })).toBeInTheDocument();
    }

    fireEvent.click(screen.getByRole("button", { name: "通讯录" }));
    expect(window.location.hash).toBe("#/contacts");

    fireEvent.click(screen.getByRole("button", { name: "收藏" }));
    expect(window.location.hash).toBe("#/favorites");
  });

  it("AppShell 在 pane=content（收藏等非聊天页）仍渲染 Rail，未被 rail=false 关闭", () => {
    renderWithProvider(
      <AppShell active="favorites" pane="content" list={<div data-testid="list-col" />}>
        <div data-testid="content-col">全部收藏</div>
      </AppShell>,
    );
    expect(screen.getByRole("navigation", { name: "主导航" })).toBeInTheDocument();
    expect(screen.getByTestId("content-col")).toBeInTheDocument();
  });

  it("pane=list（聊天列表）同样保留 Rail", () => {
    renderWithProvider(
      <AppShell active="chats" pane="list" list={<div data-testid="list-col" />}>
        <div data-testid="content-col" />
      </AppShell>,
    );
    expect(screen.getByRole("navigation", { name: "主导航" })).toBeInTheDocument();
  });
});

describe("紧凑 Rail CSS 源契约（Windows/macOS 共享 win.css）", () => {
  const winCss = readCss("../win.css");
  const macCss = readCss("../macos/macos.css");
  const block759 = mediaBlock(winCss, 759);
  const block559 = mediaBlock(winCss, 559);

  it("≤759 媒体段不再 .wx-rail{display:none}，固定 56px 窄栏且内部纵向滚动", () => {
    expect(block759).not.toBe("");
    expect(/\.wx-rail\s*\{[^}]*display\s*:\s*none/.test(block759)).toBe(false);
    expect(/\.wx-rail\s*\{[^}]*width\s*:\s*56px/.test(block759)).toBe(true);
    expect(/\.wx-rail\s*\{[^}]*overflow-y\s*:\s*auto/.test(block759)).toBe(true);
    // 内容区 flex 收缩 + min-width:0，防止横向溢出。
    expect(/\.wx-list\s*\{[^}]*min-width\s*:\s*0/.test(block759)).toBe(true);
    expect(/\.wx-content\s*\{[^}]*min-width\s*:\s*0/.test(block759)).toBe(true);
  });

  it("≤559 媒体段保持 .wx-body 为 row，不把 Rail 压成顶部横条", () => {
    expect(block559).not.toBe("");
    expect(/\.wx-body\s*\{[^}]*flex-direction\s*:\s*column/.test(block559)).toBe(false);
    expect(/\.wx-body\s*\{[^}]*flex-direction\s*:\s*row/.test(block559)).toBe(true);
    expect(/\.wx-rail\s*\{[^}]*width\s*:\s*52px/.test(block559)).toBe(true);
  });

  it("macOS 共享样式加可见性锁：data-wx-platform=macos 下 .wx-rail 强制 display:flex", () => {
    expect(
      /html\[data-wx-platform="macos"\]\s+\.wx-rail\s*\{[^}]*display\s*:\s*flex/.test(macCss),
    ).toBe(true);
  });

  it("jsdom 占位：documentElement 不出现 scrollWidth>clientWidth（真实布局见 chromium 证据）", () => {
    const de = document.documentElement;
    expect(de.scrollWidth).toBeLessThanOrEqual(de.clientWidth);
  });
});
