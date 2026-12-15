/**
 * Rail 头像真实态接线单测（缺口5）。
 *  - 真实态必须来自 auth.account：无头像走昵称首字母占位（非灰块假图），不得硬编码 Bear；
 *  - 有 avatar 时渲染图片，加载失败回退首字母；
 *  - 演示态保留既有 Bear 视觉基线。
 */
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { beforeEach, afterEach, describe, expect, it } from "vitest";
import {
  createAppService,
  createCoreClient,
  DesktopAppServiceProvider,
  type DesktopAppService,
} from "../service";
import { createFakeCore, ok } from "../service/test-utils";
import { ToastProvider } from "../ui";
import { __setDemoModeForTest } from "../demo";
import { Rail } from "../shell";

type RouteReq = { action_id: string; params?: unknown };

function makeSvc(route?: (req: RouteReq) => unknown) {
  const fake = createFakeCore((req) => (route?.(req) ?? ok({})) as never);
  const client = createCoreClient({ core: fake.handle });
  const svc = createAppService({ client });
  return { fake, svc };
}

function renderRail(svc: DesktopAppService) {
  return render(
    <DesktopAppServiceProvider service={svc}>
      <ToastProvider>
        <Rail active="chats" />
      </ToastProvider>
    </DesktopAppServiceProvider>,
  );
}

beforeEach(() => {
  window.location.hash = "#/chats";
  __setDemoModeForTest(false);
});

afterEach(() => {
  __setDemoModeForTest(false);
});

describe("Rail 头像", () => {
  it("真实态无头像：用 auth.account.name 首字母占位，不渲染硬编码 Bear", async () => {
    const { svc } = makeSvc((req) => {
      if (req.action_id === "identity.session.restore") {
        return ok({ phase: "authenticated", account: { user_id: "u1", name: "测试用户" } });
      }
      return ok({});
    });
    await svc.auth.restore();

    renderRail(svc);

    // Avatar 外层 span 带 title=昵称，内部首字符为“测”。
    const avatar = await screen.findByTitle("测试用户");
    expect(avatar).toBeInTheDocument();
    expect(avatar).toHaveTextContent("测");
    expect(screen.queryByTitle("Bear")).toBeNull();
  });

  it("真实态有 avatar：渲染图片；加载失败回退首字母占位", async () => {
    const { svc } = makeSvc((req) => {
      if (req.action_id === "identity.session.restore") {
        return ok({
          phase: "authenticated",
          account: { user_id: "u1", name: "测试用户", avatar: "https://example.com/a.png" },
        });
      }
      return ok({});
    });
    await svc.auth.restore();

    renderRail(svc);

    const img = await screen.findByRole("img", { name: "测试用户" });
    expect(img).toHaveAttribute("src", "https://example.com/a.png");

    // 图片加载失败：回退到首字母 Avatar，不保留坏图、不显示灰块。
    fireEvent.error(img);
    await waitFor(() => expect(screen.queryByRole("img", { name: "测试用户" })).toBeNull());
    expect(screen.getByTitle("测试用户")).toHaveTextContent("测");
  });

  it("演示态保留 Bear 基线（不接 auth.account）", () => {
    __setDemoModeForTest(true);
    const { svc } = makeSvc();
    renderRail(svc);
    expect(screen.getByTitle("Bear")).toBeInTheDocument();
  });
});
