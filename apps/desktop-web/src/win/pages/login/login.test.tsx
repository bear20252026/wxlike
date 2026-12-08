/**
 * 登录/会话域真实态单测（vitest + @testing-library/react + fake core）。
 *
 * 覆盖任务要求的四条：
 * ① 轮询 success 后触发 restore()，restore 投影 authenticated 才跳主界面；
 * ② cancelQrLogin 失败时保留 cancel 态并如实报错，不静默回 waiting / 不偷偷重建二维码；
 * ③ 扫码轮询抛 UNAUTHENTICATED 时触发 restore() 起重认证，仍失败回扫码页并保留原因；
 * ④ 演示态（?demo=1 等价开关）不调用任何真实 action。
 * 另附：锁屏恢复 + 密码错误内联报错。
 */
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import {
  createAppService,
  createCoreClient,
  DesktopAppServiceProvider,
  type DesktopAppService,
} from "../../service";
import { createFakeCore, domainError, fail, ok, type FakeCore } from "../../service/test-utils";
import { __setDemoModeForTest } from "../../demo";
import { ACTIONS } from "../../../shell/core-contract";
import { LoginContent } from "../login";

const QR_POLL_ACTION = "identity.qr_login.poll";

function renderLogin(core: FakeCore, state = "waiting") {
  const client = createCoreClient({ core: core.handle });
  const svc: DesktopAppService = createAppService({ client });
  const utils = render(
    <DesktopAppServiceProvider service={svc}>
      <LoginContent state={state} />
    </DesktopAppServiceProvider>,
  );
  return { ...utils, svc, core };
}

function countAction(core: FakeCore, actionId: string): number {
  return core.calls.filter((c) => c.action_id === actionId).length;
}

beforeEach(() => {
  __setDemoModeForTest(false);
});

afterEach(() => {
  __setDemoModeForTest(null);
  window.location.hash = "";
});

describe("LoginContent 真实态", () => {
  it("① 轮询 success 后触发 restore，authenticated 后进入 #/chats", async () => {
    const core = createFakeCore();
    let restoreCount = 0;
    core.setRoute((req) => {
      if (req.action_id === ACTIONS.restore) {
        restoreCount += 1;
        return ok(
          restoreCount === 1
            ? { phase: "signed_out" }
            : { phase: "authenticated", account: { user_id: "u1", name: "Bear" } },
        );
      }
      if (req.action_id === ACTIONS.qrCreate) {
        return ok({ challenge_id: "c1", state: "WAITING", qr_content: "qr-payload" });
      }
      if (req.action_id === QR_POLL_ACTION) {
        return ok({ challenge_id: "c1", state: "SUCCESS" });
      }
      return ok({});
    });

    renderLogin(core);

    // 启动恢复后自动发起扫码
    await waitFor(() => expect(countAction(core, ACTIONS.qrCreate)).toBeGreaterThanOrEqual(1));
    // 轮询 success → 必须再调一次 restore（不直接相信本地 phase）
    await waitFor(() => expect(restoreCount).toBeGreaterThanOrEqual(2));
    // restore 投影 authenticated → 跳主界面
    await waitFor(() => expect(window.location.hash).toContain("/chats"));
    expect(countAction(core, ACTIONS.restore)).toBeGreaterThanOrEqual(2);
  });

  it("② cancelQrLogin 失败：保留 cancel 态并报错，不静默回 waiting", async () => {
    const core = createFakeCore();
    core.setRoute((req) => {
      if (req.action_id === ACTIONS.restore) return ok({ phase: "signed_out" });
      if (req.action_id === ACTIONS.qrCreate) return ok({ challenge_id: "c1", state: "WAITING" });
      if (req.action_id === QR_POLL_ACTION) return ok({ challenge_id: "c1", state: "WAITING" });
      if (req.action_id === ACTIONS.qrCancel) {
        // 桥侧依赖不可用 → service 归一为 TIMEOUT（retryable）
        return fail(domainError("DEPENDENCY_UNAVAILABLE", "cancel timeout", { retryable: true }));
      }
      return ok({});
    });

    renderLogin(core);

    const cancelBtn = await screen.findByTestId("wx-qr-cancel");
    await act(async () => {
      fireEvent.click(cancelBtn);
    });

    // cancel 失败如实报错
    await waitFor(() => expect(screen.getByTestId("wx-qr-cancel-error")).toBeTruthy());
    // 仍停留在 cancel 态（有"重新扫码"入口），而不是静默回到 waiting
    expect(screen.getByTestId("wx-qr-restart")).toBeTruthy();
    // 没有偷偷重新创建二维码
    expect(countAction(core, ACTIONS.qrCreate)).toBe(1);
    expect(countAction(core, ACTIONS.qrCancel)).toBe(1);
  });

  it("③ 轮询 UNAUTHENTICATED：触发 restore 起重认证，仍失败回扫码页并保留原因", async () => {
    const core = createFakeCore();
    let restoreCount = 0;
    let pollCount = 0;
    core.setRoute((req) => {
      if (req.action_id === ACTIONS.restore) {
        restoreCount += 1;
        return ok({ phase: "signed_out" });
      }
      if (req.action_id === ACTIONS.qrCreate) return ok({ challenge_id: "c1", state: "WAITING" });
      if (req.action_id === QR_POLL_ACTION) {
        pollCount += 1;
        // 第一次轮询会话过期；之后恢复正常等待，避免死循环
        if (pollCount === 1) {
          return fail(domainError("UNAUTHENTICATED", "session expired"));
        }
        return ok({ challenge_id: "c1", state: "WAITING" });
      }
      return ok({});
    });

    renderLogin(core);

    await waitFor(() => expect(countAction(core, ACTIONS.qrCreate)).toBeGreaterThanOrEqual(1));
    // UNAUTH 后触发 restore() 起重认证
    await waitFor(() => expect(restoreCount).toBeGreaterThanOrEqual(2));
    // 仍未认证 → 回到扫码页（重新发起 startQrLogin）
    await waitFor(() => expect(countAction(core, ACTIONS.qrCreate)).toBeGreaterThanOrEqual(2));
    // 失败原因文案保留在扫码卡上
    await waitFor(() => expect(screen.getByTestId("wx-login-notice")).toBeTruthy());
    expect(screen.getByTestId("wx-login-notice").textContent).toContain("session expired");
  });

  it("④ 演示态不调用任何真实 action，且保留 fixture 文案", async () => {
    __setDemoModeForTest(true);
    const core = createFakeCore();
    const client = createCoreClient({ core: core.handle });
    const svc = createAppService({ client });

    render(
      <DesktopAppServiceProvider service={svc}>
        <LoginContent state="waiting" />
      </DesktopAppServiceProvider>,
    );

    // 演示态五态预览文案（WaitingLogin 标题）
    expect(await screen.findByText("扫码登录")).toBeTruthy();
    expect(screen.getByLabelText("二维码占位方块（非真实可扫二维码）")).toBeTruthy();
    // 不发起 restore / qrCreate 等任何 action
    expect(core.calls.length).toBe(0);
  });

  it("锁屏恢复：locked 投影只显示遮罩+账号名，密码错误内联报错并走 unlock", async () => {
    const core = createFakeCore();
    core.setRoute((req) => {
      if (req.action_id === ACTIONS.restore) {
        return ok({ phase: "locked", account: { user_id: "u1", name: "Bear" } });
      }
      if (req.action_id === ACTIONS.unlock) {
        return fail(domainError("UNAUTHENTICATED", "bad password"));
      }
      return ok({});
    });

    renderLogin(core);

    const password = await screen.findByTestId("wx-lock-password");
    expect(screen.getByText("Bear")).toBeTruthy();
    // 锁屏不渲染扫码/会话等其它数据：没有二维码卡
    expect(screen.queryByTestId("wx-tab-qr")).toBeNull();

    await act(async () => {
      fireEvent.change(password, { target: { value: "wrong-pass" } });
      fireEvent.click(screen.getByTestId("wx-lock-submit"));
    });

    await waitFor(() => expect(screen.getByTestId("wx-lock-error")).toBeTruthy());
    expect(screen.getByTestId("wx-lock-error").textContent).toContain("密码错误");
    expect(countAction(core, ACTIONS.unlock)).toBe(1);
  });

  it("密码登录：VALIDATION 内联、UNAUTHENTICATED 显示凭据错误", async () => {
    const core = createFakeCore();
    core.setRoute((req) => {
      if (req.action_id === ACTIONS.restore) return ok({ phase: "signed_out" });
      if (req.action_id === ACTIONS.login) {
        return fail(domainError("UNAUTHENTICATED", "invalid credentials"));
      }
      return ok({});
    });

    renderLogin(core);

    const passwordTab = await screen.findByTestId("wx-tab-password");
    await act(async () => {
      fireEvent.click(passwordTab);
    });
    const username = await screen.findByTestId("wx-login-username");
    const password = screen.getByTestId("wx-login-password");
    await act(async () => {
      fireEvent.change(username, { target: { value: "bear" } });
      fireEvent.change(password, { target: { value: "secret" } });
      fireEvent.click(screen.getByTestId("wx-login-submit"));
    });

    await waitFor(() => expect(screen.getByTestId("wx-login-credential-error")).toBeTruthy());
    expect(countAction(core, ACTIONS.login)).toBe(1);
  });
});
