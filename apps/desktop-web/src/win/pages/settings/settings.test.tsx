/**
 * 设置页真实态/演示态单测（D 路）。
 * 覆盖：
 *  ① preferences 写失败 → service 回滚快照、受控开关回退、抛出 ServiceError 并 toast；
 *  ② 主题切换真实落到 document.documentElement（data-wx-theme）并写 preferences；
 *  ④ 未实现设置项点击给明确提示且不调任何 action；
 *  ⑤ 演示态挂载/读写都不调 action，写操作提示「演示态不可保存」。
 */
import { render, screen, fireEvent, waitFor, within } from "@testing-library/react";
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import {
  DesktopAppServiceProvider,
  createAppService,
  createCoreClient,
  ServiceError,
  type DesktopAppService,
} from "../../service";
import { createFakeCore, ok, fail, domainError, type FakeCore } from "../../service/test-utils";
import { ToastProvider } from "../../ui";
import { ThemeProvider, __setThemeServiceForTest } from "../../theme";
import { SettingsContent } from "../settings";
import { __setDemoModeForTest } from "../../demo";

function makeService(route: (req: { action_id: string; params: unknown }) => unknown): {
  svc: DesktopAppService;
  fake: FakeCore;
} {
  const fake = createFakeCore((req) => route(req) as never);
  const client = createCoreClient({ core: fake.handle });
  const svc = createAppService({ client });
  return { svc, fake };
}

function renderSettings(svc: DesktopAppService, tab = "general") {
  return render(
    <ThemeProvider>
      <ToastProvider>
        <DesktopAppServiceProvider service={svc}>
          <SettingsContent tab={tab} />
        </DesktopAppServiceProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

beforeEach(() => {
  window.localStorage.clear();
  __setDemoModeForTest(false);
  __setThemeServiceForTest(null);
});

afterEach(() => {
  __setDemoModeForTest(false);
  __setThemeServiceForTest(null);
});

describe("设置 · 真实态 preferences", () => {
  it("① 写失败回滚开关并暴露 ServiceError", async () => {
    const { svc, fake } = makeService((req) => {
      if (req.action_id === "preferences.get") {
        return ok({ theme: "system", auto_translate: false });
      }
      if (req.action_id === "preferences.set") {
        return fail(domainError("INTERNAL", "模拟写失败"));
      }
      return ok({});
    });
    __setThemeServiceForTest(svc);
    renderSettings(svc);

    const sw = await screen.findByRole("switch", { name: "自动翻译聊天消息" });
    expect(sw).toHaveAttribute("aria-checked", "false");

    fireEvent.click(sw);

    // 乐观更新后写失败：service 回滚快照，受控开关回到 false。
    await waitFor(() => expect(sw).toHaveAttribute("aria-checked", "false"));
    expect(svc.settings.snapshot().preferences?.auto_translate).toBe(false);

    // 页面 toast 暴露失败原因。
    await screen.findByText(/设置保存失败，已回滚/);

    // 确实发出了带 patch 的写请求。
    const setCall = fake.calls.find((c) => c.action_id === "preferences.set");
    expect(setCall?.params).toMatchObject({ patch: { auto_translate: true } });

    // 直接驱动 service 时错误类型为 ServiceError。
    const err = await svc.settings.setPreferences({ auto_translate: true }).catch((e) => e);
    expect(err).toBeInstanceOf(ServiceError);
    expect((err as ServiceError).message).toContain("模拟写失败");
  });

  it("② 主题切换真实落到 document.documentElement 并写 preferences", async () => {
    const { svc, fake } = makeService((req) => {
      if (req.action_id === "preferences.get") return ok({ theme: "system" });
      if (req.action_id === "preferences.set") return ok({ theme: "dark" });
      return ok({});
    });
    __setThemeServiceForTest(svc);
    renderSettings(svc);

    const group = await screen.findByRole("group", { name: "外观主题" });
    const darkBtn = within(group).getByRole("button", { name: "深色" });
    fireEvent.click(darkBtn);

    await waitFor(() => expect(document.documentElement.dataset.wxTheme).toBe("dark"));

    const setCall = fake.calls.find((c) => c.action_id === "preferences.set");
    expect(setCall?.params).toMatchObject({ patch: { theme: "dark" } });
  });

  it("④ 未实现设置项点击给出明确提示且不调 action", async () => {
    const { svc, fake } = makeService((req) => {
      if (req.action_id === "preferences.get") return ok({});
      if (req.action_id === "app.server.config.get") {
        return ok({
          base_url: "http://127.0.0.1:8099",
          default_base_url: "http://127.0.0.1:8099",
          source: "default",
          configurable: true,
        });
      }
      return ok({});
    });
    renderSettings(svc, "account");

    const btn = await screen.findByRole("button", { name: "更改存储位置" });
    expect(btn).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(btn);

    // 点击后出现 toast（全角冒号区分于面板内的说明文字），不是静默无反应。
    await screen.findByText(/当前版本未实现：/);

    // 没有任何存储/自启 action 被调用。
    const forbidden = fake.calls.filter((c) => /storage|autostart/.test(c.action_id));
    expect(forbidden).toHaveLength(0);
  });
});

describe("设置 · 演示态", () => {
  it("⑤ 挂载与读写都不调 action，写操作提示演示态不可保存", async () => {
    __setDemoModeForTest(true);
    const { svc, fake } = makeService(() => ok({}));
    renderSettings(svc, "general");

    // 演示态挂载不读 preferences。
    await waitFor(() => expect(fake.calls.length).toBe(0));

    // 开关写操作：本地预览 + 明确提示，不发 preferences.set。
    const sw = screen.getByRole("switch", { name: "自动翻译聊天消息" });
    fireEvent.click(sw);
    await screen.findByText(/演示态不可保存/);

    // 主题写操作同样不发 action。
    const group = screen.getByRole("group", { name: "外观主题" });
    fireEvent.click(within(group).getByRole("button", { name: "深色" }));

    await waitFor(() => expect(fake.calls.length).toBe(0));
    expect(fake.calls.some((c) => c.action_id === "preferences.get")).toBe(false);
    expect(fake.calls.some((c) => c.action_id === "preferences.set")).toBe(false);
  });
});
