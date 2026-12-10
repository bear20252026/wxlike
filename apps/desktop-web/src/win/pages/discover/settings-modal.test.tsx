/**
 * 发现页设置弹窗退出登录接线测试（r42/a2）。
 *
 * 只覆盖 DiscoverSettingsModal 内的退出按钮（其余按钮不在本次范围）：
 *  - 未登录（无 account）时禁用；
 *  - 已登录点击后调用真实 action `identity.session.logout`（service.auth.logout）；
 *  - signingOut 期间按钮显示“退出中…”并禁用，防止重复提交；
 *  - 成功后 toast 反馈。
 */
import { beforeEach, describe, expect, it } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import {
  DesktopAppServiceProvider,
  createAppService,
  createCoreClient,
  type DesktopAppService,
} from "../../service";
import { createFakeCore, ok, type FakeCore } from "../../service/test-utils";
import { ToastProvider } from "../../ui";
import { __setDemoModeForTest } from "../../demo";
import { DiscoverSettingsModal } from "./settings-modal";

type RouteReq = { action_id: string; params?: unknown };

function makeService(route?: (req: RouteReq) => unknown): { fake: FakeCore; service: DesktopAppService } {
  const fake = createFakeCore((req) => (route?.(req) ?? ok({})) as never);
  const client = createCoreClient({ core: fake.handle });
  const service = createAppService({
    client,
    now: () => 1_700_000_000_000,
    uuid: () => "fixed-uuid-1",
  });
  return { fake, service };
}

function renderModal(service: DesktopAppService) {
  return render(
    <DesktopAppServiceProvider service={service}>
      <ToastProvider>
        <DiscoverSettingsModal open onClose={() => undefined} />
      </ToastProvider>
    </DesktopAppServiceProvider>,
  );
}

beforeEach(() => {
  __setDemoModeForTest(false);
});

describe("DiscoverSettingsModal 退出登录", () => {
  it("未登录（无 account）时退出按钮禁用", () => {
    const { service } = makeService(() => ok({}));
    renderModal(service);
    expect(screen.getByRole("button", { name: "退出登录" })).toBeDisabled();
  });

  it("已登录点击退出：调用 identity.session.logout 并提示已退出", async () => {
    const { fake, service } = makeService((req) => {
      if (req.action_id === "identity.session.restore") {
        return ok({ phase: "authenticated", account: { user_id: "u1", name: "Bear" } });
      }
      if (req.action_id === "identity.session.logout") return ok({});
      return ok({});
    });
    await service.auth.restore();
    renderModal(service);

    const btn = await screen.findByRole("button", { name: "退出登录" });
    expect(btn).toBeEnabled();
    fireEvent.click(btn);

    await waitFor(() =>
      expect(fake.calls.some((c) => c.action_id === "identity.session.logout")).toBe(true),
    );
    expect(await screen.findByText("已退出登录")).toBeInTheDocument();
  });

  it("退出进行中按钮显示“退出中…”并禁用，防止重复提交", async () => {
    let resolveLogout: (value: unknown) => void = () => undefined;
    const { service } = makeService((req) => {
      if (req.action_id === "identity.session.restore") {
        return ok({ phase: "authenticated", account: { user_id: "u1", name: "Bear" } });
      }
      if (req.action_id === "identity.session.logout") {
        return new Promise((resolve) => {
          resolveLogout = resolve;
        });
      }
      return ok({});
    });
    await service.auth.restore();
    renderModal(service);

    const btn = await screen.findByRole("button", { name: "退出登录" });
    fireEvent.click(btn);

    const pending = await screen.findByRole("button", { name: "退出中…" });
    expect(pending).toBeDisabled();

    resolveLogout({});
    expect(await screen.findByText("已退出登录")).toBeInTheDocument();
  });
});
