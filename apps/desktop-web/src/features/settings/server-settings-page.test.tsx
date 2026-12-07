import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { AppProvider } from "../../shell/store";
import { createFixtureCore } from "../../shell/adapters/fixture/fixture-core";
import {
  ACTIONS,
  domainError,
  fail,
  ok,
  type ActionRequest,
  type ActionResponse,
  type CoreHandle,
} from "../../shell/core-contract";
import { createTestPlatform } from "../../test/helpers";
import { ServerSettingsPage, validateServerBaseUrl } from "./server-settings-page";

function coreWith(
  handlers: Record<string, (params: Record<string, unknown>) => Promise<ActionResponse<unknown>>>,
) {
  const fixture = createFixtureCore({ latencyMs: 0 });
  const calls: { action: string; params: unknown }[] = [];
  const core: CoreHandle = {
    dispatch: <T,>(request: ActionRequest): Promise<ActionResponse<T>> => {
      calls.push({ action: request.action_id, params: request.params });
      const handler = handlers[request.action_id];
      if (handler) return handler(request.params as Record<string, unknown>) as Promise<ActionResponse<T>>;
      return fixture.dispatch<T>(request);
    },
    subscribe: (cursor, handler) => fixture.subscribe(cursor, handler),
    capabilities: () => fixture.capabilities(),
  };
  return { core, calls };
}

const configOk = async () =>
  ok({
    base_url: "https://im.example.com",
    default_base_url: "https://im.example.com",
    source: "default" as const,
    configurable: true,
  });

const statusOffline = async () =>
  ok({
    state: "offline" as const,
    base_url: "https://im.example.com",
    attempts: 3,
    last_error: "连接被拒绝",
    last_event_at_ms: Date.now(),
  });

function renderPage(core: CoreHandle, onClose?: () => void) {
  return render(
    <AppProvider core={core} platform={createTestPlatform()} fixture={null} source="fixture">
      <ServerSettingsPage onClose={onClose} />
    </AppProvider>,
  );
}

describe("validateServerBaseUrl 客户端校验", () => {
  it("空值/非 http 前缀/尾斜杠/非法格式均拒绝，合法地址通过", () => {
    expect(validateServerBaseUrl("")).toMatch(/不能为空/);
    expect(validateServerBaseUrl("   ")).toMatch(/不能为空/);
    expect(validateServerBaseUrl("ftp://im.example.com")).toMatch(/http/);
    expect(validateServerBaseUrl("https://im.example.com/")).toMatch(/尾斜杠/);
    expect(validateServerBaseUrl("not-a-url")).toMatch(/格式不正确/);
    expect(validateServerBaseUrl("http://im.example.com")).toBeNull();
    expect(validateServerBaseUrl("https://srv.example:8443")).toBeNull();
  });
});

describe("ServerSettingsPage 服务器地址设置", () => {
  it("读取配置预填输入框，并展示连接状态真实字段", async () => {
    const { core } = coreWith({
      [ACTIONS.serverConfigGet]: configOk,
      [ACTIONS.connectionStatus]: statusOffline,
    });
    renderPage(core);

    expect(await screen.findByTestId("server-config-input")).toHaveValue("https://im.example.com");
    expect(screen.getByTestId("server-status-state")).toHaveTextContent("离线");
    expect(screen.getByTestId("server-status-base-url")).toHaveTextContent("https://im.example.com");
    expect(screen.getByTestId("server-status-attempts")).toHaveTextContent("3");
    expect(screen.getByTestId("server-status-last-error")).toHaveTextContent("连接被拒绝");
  });

  it("客户端校验失败时不发起 serverConfigSet，并内联提示格式问题", async () => {
    const { core, calls } = coreWith({
      [ACTIONS.serverConfigGet]: configOk,
      [ACTIONS.connectionStatus]: statusOffline,
    });
    renderPage(core);
    await screen.findByTestId("server-config-input");
    const user = userEvent.setup();

    await user.clear(screen.getByTestId("server-config-input"));
    await user.type(screen.getByTestId("server-config-input"), "ftp://bad-host");
    await user.click(screen.getByTestId("server-config-save"));

    expect(await screen.findByRole("alert")).toHaveTextContent(/http/);
    expect(calls.some((call) => call.action === ACTIONS.serverConfigSet)).toBe(false);
  });

  it("保存成功后提交地址、提示并调用 onClose", async () => {
    const onClose = vi.fn();
    const { core, calls } = coreWith({
      [ACTIONS.serverConfigGet]: configOk,
      [ACTIONS.connectionStatus]: statusOffline,
      [ACTIONS.serverConfigSet]: async () => ok({ base_url: "https://srv.example:8443", applied: true }),
    });
    renderPage(core, onClose);
    await screen.findByTestId("server-config-input");
    const user = userEvent.setup();

    await user.clear(screen.getByTestId("server-config-input"));
    await user.type(screen.getByTestId("server-config-input"), "https://srv.example:8443");
    await user.click(screen.getByTestId("server-config-save"));

    await waitFor(() => expect(calls.some((call) => call.action === ACTIONS.serverConfigSet)).toBe(true));
    const setCall = calls.find((call) => call.action === ACTIONS.serverConfigSet);
    expect(setCall?.params).toMatchObject({ base_url: "https://srv.example:8443" });
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("服务端 VALIDATION 失败时内联如实提示，不调用 onClose", async () => {
    const onClose = vi.fn();
    const { core } = coreWith({
      [ACTIONS.serverConfigGet]: configOk,
      [ACTIONS.connectionStatus]: statusOffline,
      [ACTIONS.serverConfigSet]: async () => fail(domainError("VALIDATION", "地址格式不合法", "test")),
    });
    renderPage(core, onClose);
    await screen.findByTestId("server-config-input");
    const user = userEvent.setup();

    await user.clear(screen.getByTestId("server-config-input"));
    await user.type(screen.getByTestId("server-config-input"), "http://good.example");
    await user.click(screen.getByTestId("server-config-save"));

    expect(await screen.findByRole("alert")).toHaveTextContent("地址格式不合法");
    expect(onClose).not.toHaveBeenCalled();
  });

  it("点击立即重连派发 connectionReconnect", async () => {
    const { core, calls } = coreWith({
      [ACTIONS.serverConfigGet]: configOk,
      [ACTIONS.connectionStatus]: async () =>
        ok({ state: "online", base_url: "https://im.example.com", attempts: 1, last_error: null, last_event_at_ms: Date.now() }),
      [ACTIONS.connectionReconnect]: async () => ok({ state: "connecting" }),
    });
    renderPage(core);
    await screen.findByTestId("server-reconnect");
    const user = userEvent.setup();
    await user.click(screen.getByTestId("server-reconnect"));
    await waitFor(() => expect(calls.some((call) => call.action === ACTIONS.connectionReconnect)).toBe(true));
  });

  it("没有 onClose 时也能独立渲染（首次填写场景），不显示关闭按钮", async () => {
    const { core } = coreWith({
      [ACTIONS.serverConfigGet]: configOk,
      [ACTIONS.connectionStatus]: statusOffline,
    });
    renderPage(core);
    expect(await screen.findByTestId("server-settings-page")).toBeInTheDocument();
    expect(screen.queryByTestId("server-settings-close")).not.toBeInTheDocument();
    expect(screen.getByText(/不会在本机部署或启动服务端/)).toBeInTheDocument();
  });
});
