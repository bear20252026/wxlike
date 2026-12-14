/**
 * NotificationLayer 双模式测试（r2/web 去演示态泄漏 + 缺口8 管线接入）。
 *
 * 真实态：挂载入站消息管线（svc.message/svc.conversation 事件流）；无新消息时
 * 不渲染任何占位/假通知卡，也不调 hostNotify；演示态保留原 fixture 通知卡。
 * 注：hostNotify 仅在 macOS 宿主（isMac）触发，jsdom 下不具备该环境，
 * 故演示态只断言卡片内容；真实态“不调用 hostNotify”是本文件的关键泄漏守卫。
 * 管线决策/去重/失败路径在 notification-pipeline.test.ts 单测覆盖。
 */
import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import type { ReactNode } from "react";
import { render, screen } from "@testing-library/react";
import {
  DesktopAppServiceProvider,
  createAppService,
  createCoreClient,
  type CoreClient,
  type DesktopAppService,
} from "../service";
import { createFakeCore, ok } from "../service/test-utils";
import { __setDemoModeForTest } from "../demo";
import { NotificationLayer } from "./overlays";

const mockWinClient: { current: CoreClient | null } = { current: null };

vi.mock("../service", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../service")>();
  return {
    ...actual,
    getWinCoreClient: () => mockWinClient.current ?? actual.getWinCoreClient(),
    // 页面统一经 getWinBridgeApi() 取桥；测试把它接到同一个 fake core，保持调用断言不变。
    getWinBridgeApi: () =>
      actual.createWinBridgeApi(mockWinClient.current ?? actual.getWinCoreClient()),
  };
});

const hoisted = vi.hoisted(() => ({
  hostNotify: vi.fn(async () => true),
}));

// overlays.tsx 副作用 import 了 ../macos/integration，其依赖的 host 边界一并 mock。
vi.mock("../macos/host", () => ({
  hostNotify: hoisted.hostNotify,
  hostFocusWindow: vi.fn(async () => undefined),
  hostSetBadge: vi.fn(async () => undefined),
  hostCloseWindow: vi.fn(async () => undefined),
  onDragDrop: vi.fn(() => () => {}),
  onMacMenu: vi.fn(() => () => {}),
  onNotificationClick: vi.fn(() => () => {}),
}));

function makeService(): DesktopAppService {
  const fake = createFakeCore(() => ok({}));
  const client = createCoreClient({ core: fake.handle });
  const service = createAppService({ client, now: () => 1_700_000_000_000, uuid: () => "fixed-uuid-1" });
  mockWinClient.current = client;
  return service;
}

function renderLayer(service: DesktopAppService, ui: ReactNode) {
  return render(<DesktopAppServiceProvider service={service}>{ui}</DesktopAppServiceProvider>);
}

beforeEach(() => {
  __setDemoModeForTest(false);
  hoisted.hostNotify.mockClear();
});

afterEach(() => {
  __setDemoModeForTest(null);
});

describe("NotificationLayer 真实态", () => {
  it("无入站消息时不渲染通知栈/旧空态，不调 hostNotify、不出现演示文案", () => {
    const service = makeService();
    renderLayer(service, <NotificationLayer open />);

    expect(screen.queryByTestId("notify-stack")).toBeNull();
    expect(screen.queryByTestId("notification-empty")).toBeNull();
    expect(screen.queryByText(/演示通知/)).toBeNull();
    expect(screen.queryByText(/你有一条新的会话消息/)).toBeNull();
    expect(hoisted.hostNotify).not.toHaveBeenCalled();
  });

  it("open=false 时不渲染任何通知卡", () => {
    const service = makeService();
    renderLayer(service, <NotificationLayer open={false} />);
    expect(screen.queryByTestId("notify-stack")).toBeNull();
    expect(screen.queryByTestId("notification-empty")).toBeNull();
  });
});

describe("NotificationLayer 演示态", () => {
  it("保留演示通知卡与 fixture 文案", async () => {
    __setDemoModeForTest(true);
    const service = makeService();
    renderLayer(service, <NotificationLayer open />);

    expect(await screen.findByText(/演示通知/)).toBeInTheDocument();
    expect(screen.getByText(/你有一条新的会话消息/)).toBeInTheDocument();
  });
});
