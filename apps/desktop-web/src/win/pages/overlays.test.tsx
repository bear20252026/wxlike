/**
 * NotificationLayer 双模式测试（r2/web 去演示态泄漏）。
 *
 * 真实态：没有真实通知数据源时渲染“当前版本未接入”空态，不调 hostNotify、
 * 不伪造“演示通知/新消息”条目；演示态保留原 fixture 通知卡。
 * 注：hostNotify 仅在 macOS 宿主（isMac）触发，jsdom 下不具备该环境，
 * 故演示态只断言卡片内容；真实态“不调用 hostNotify”是本文件的关键泄漏守卫。
 */
import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { __setDemoModeForTest } from "../demo";
import { NotificationLayer } from "./overlays";

const hoisted = vi.hoisted(() => ({
  hostNotify: vi.fn(async () => true),
}));

// overlays.tsx 副作用 import 了 ../macos/integration，其依赖的 host 边界一并 mock。
vi.mock("../macos/host", () => ({
  hostNotify: hoisted.hostNotify,
  hostFocusWindow: vi.fn(async () => undefined),
  hostSetBadge: vi.fn(async () => undefined),
  onDragDrop: vi.fn(() => () => {}),
  onMacMenu: vi.fn(() => () => {}),
  onNotificationClick: vi.fn(() => () => {}),
}));

beforeEach(() => {
  __setDemoModeForTest(false);
  hoisted.hostNotify.mockClear();
});

afterEach(() => {
  __setDemoModeForTest(null);
});

describe("NotificationLayer 真实态", () => {
  it("open 时显示未接入空态，不调 hostNotify、不出现演示通知文案", async () => {
    render(<NotificationLayer open />);

    expect(await screen.findByTestId("notification-empty")).toBeInTheDocument();
    expect(screen.getByText(/通知中心当前版本未接入/)).toBeInTheDocument();
    expect(screen.queryByText(/演示通知/)).toBeNull();
    expect(screen.queryByText(/你有一条新的会话消息/)).toBeNull();
    expect(hoisted.hostNotify).not.toHaveBeenCalled();
  });

  it("open=false 时不渲染任何通知卡", () => {
    render(<NotificationLayer open={false} />);
    expect(screen.queryByTestId("notification-empty")).toBeNull();
  });
});

describe("NotificationLayer 演示态", () => {
  it("保留演示通知卡与 fixture 文案", async () => {
    __setDemoModeForTest(true);
    render(<NotificationLayer open />);

    expect(await screen.findByText(/演示通知/)).toBeInTheDocument();
    expect(screen.getByText(/你有一条新的会话消息/)).toBeInTheDocument();
  });
});
