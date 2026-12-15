/**
 * 设置页真实态/演示态单测（D 路）。
 * 覆盖：
 *  ① preferences 写失败 → service 回滚快照、受控开关回退、抛出 ServiceError 并 toast；
 *  ② 主题切换真实落到 document.documentElement（data-wx-theme）并写 preferences；
 *  ④ 未实现设置项点击给明确提示且不调任何 action；
 *  ⑤ 演示态挂载/读写都不调 action，写操作提示「演示态不可保存」。
 */
import { render, screen, fireEvent, waitFor, within } from "@testing-library/react";
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import {
  DesktopAppServiceProvider,
  createAppService,
  createCoreClient,
  ServiceError,
  type CoreClient,
  type DesktopAppService,
} from "../../service";
import { createFakeCore, ok, fail, domainError, type FakeCore } from "../../service/test-utils";
import { ToastProvider } from "../../ui";
import { ThemeProvider, __setThemeServiceForTest } from "../../theme";
import { SettingsContent } from "../settings";
import { __setDemoModeForTest } from "../../demo";
// 期望值直接读 package.json（与 vite/vitest define 注入的 VITE_APP_VERSION 同源），
// 不在测试里硬编码版本号，避免发版升版本后断言漂移。
import pkg from "../../../../package.json";

// 账号页的 StorageSection/AutostartSection 直接用 getWinCoreClient() 单例，
// 测试必须把 fake client 注入该单例（与 group-settings.test.tsx 同款），
// 否则只读探测会走默认适配器挂起，存储区一直停在 loading、按钮不渲染。
const mockWinClient: { current: CoreClient | null } = { current: null };

vi.mock("../../service", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../service")>();
  return {
    ...actual,
    getWinCoreClient: () => mockWinClient.current ?? actual.getWinCoreClient(),
    // 存储/自启/快捷键等统一经 getWinBridgeApi()；测试接到同一个 fake core。
    getWinBridgeApi: () =>
      actual.createWinBridgeApi(mockWinClient.current ?? actual.getWinCoreClient()),
  };
});

function makeService(route: (req: { action_id: string; params: unknown }) => unknown): {
  svc: DesktopAppService;
  fake: FakeCore;
} {
  const fake = createFakeCore((req) => route(req) as never);
  const client = createCoreClient({ core: fake.handle });
  const svc = createAppService({ client });
  mockWinClient.current = client;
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
  mockWinClient.current = null;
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

    // “更改存储位置”是禁用占位：不得触发任何写 action。
    // 挂载期的 storage.status/storage.location/platform.autostart.get 是只读探测，允许；
    // 缓存清理、存储迁移、自启写必须为 0。
    const forbidden = fake.calls.filter((c) =>
      /storage\.cache\.clear|storage\.location\.set|platform\.autostart\.set/.test(c.action_id),
    );
    expect(forbidden).toHaveLength(0);
  });

  it("④b 账号页挂载即只读展示真实存储/自启状态（fake 空响应不崩）", async () => {
    const { svc } = makeService((req) => {
      if (req.action_id === "preferences.get") return ok({});
      if (req.action_id === "app.server.config.get") return ok({ base_url: "", default_base_url: "", source: "default", configurable: true });
      return ok({});
    });
    renderSettings(svc, "account");

    // 存储区与自启区标题渲染；fake 空对象下不抛错、不显示虚构路径。
    expect(await screen.findByText("存储空间")).toBeInTheDocument();
    expect(screen.getByText("开机启动")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "更改存储位置" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
  });
});

describe("设置 · 系统全局快捷键（platform.shortcut）", () => {
  it("注册成功后显示本次会话已注册，注销调用 platform.shortcut.unregister", async () => {
    const { svc, fake } = makeService((req) => {
      if (req.action_id === "preferences.get") return ok({});
      if (req.action_id === "platform.shortcut.register") return ok({ registered: true });
      if (req.action_id === "platform.shortcut.unregister") return ok({ registered: false });
      return ok({});
    });
    renderSettings(svc, "shortcuts");

    const input = await screen.findByRole("textbox", { name: "全局快捷键组合" });
    expect(input).toHaveValue("CmdOrCtrl+Shift+K");

    fireEvent.click(screen.getByRole("button", { name: "注册" }));
    await waitFor(() => {
      const call = fake.calls.find((c) => c.action_id === "platform.shortcut.register");
      expect(call?.params).toMatchObject({ accelerator: "CmdOrCtrl+Shift+K" });
    });
    expect(await screen.findByText(/本次会话已注册：CmdOrCtrl\+Shift\+K/)).toBeInTheDocument();

    const unregisterBtn = screen.getByRole("button", { name: "注销" });
    expect(unregisterBtn).toBeEnabled();
    fireEvent.click(unregisterBtn);
    await waitFor(() => {
      const call = fake.calls.find((c) => c.action_id === "platform.shortcut.unregister");
      expect(call?.params).toMatchObject({ accelerator: "CmdOrCtrl+Shift+K" });
    });
  });

  it("注册冲突/失败时回显真实错误，不标记已注册、不调注销", async () => {
    const { svc, fake } = makeService((req) => {
      if (req.action_id === "preferences.get") return ok({});
      if (req.action_id === "platform.shortcut.register") {
        return fail(domainError("CONFLICT", "快捷键已被其他应用占用"));
      }
      return ok({});
    });
    renderSettings(svc, "shortcuts");

    await screen.findByRole("textbox", { name: "全局快捷键组合" });
    fireEvent.click(screen.getByRole("button", { name: "注册" }));

    expect(await screen.findByText(/全局快捷键操作失败：.*快捷键已被其他应用占用/)).toBeInTheDocument();
    expect(screen.queryByText(/本次会话已注册/)).toBeNull();
    expect(fake.calls.some((c) => c.action_id === "platform.shortcut.unregister")).toBe(false);
  });
});

describe("设置 · 关于版本口径", () => {
  it("app.info 返回 Cargo 版本时优先显示并标注来源为 app.info", async () => {
    const { svc } = makeService((req) => {
      if (req.action_id === "preferences.get") return ok({});
      if (req.action_id === "app.info") {
        return ok({
          name: "wxlike-desktop",
          version: "9.9.9",
          platform: "windows",
          arch: "x86_64",
          build_profile: "release",
          commit: "abc1234",
          built_at: "2026-12-12",
        });
      }
      return ok({});
    });
    renderSettings(svc, "about");

    expect(await screen.findByText(/v9\.9\.9-/)).toBeInTheDocument();
    expect(screen.getByText(/app\.info（Cargo\.toml version/)).toBeInTheDocument();
  });

  it("app.info 无有效版本时回退构建常量 VITE_APP_VERSION，不伪造", async () => {
    const { svc } = makeService((req) => {
      if (req.action_id === "preferences.get") return ok({});
      if (req.action_id === "app.info") return ok({});
      return ok({});
    });
    renderSettings(svc, "about");

    // vitest 经 vitest.config.ts 的 define 注入 package.json version（与 vite.config.ts 同源）；
    // 期望值从 package.json 派生，不硬编码具体版本，发版升版无需改本断言。
    const expectedVersion = pkg.version.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    expect(await screen.findByText(new RegExp(`v${expectedVersion}-`))).toBeInTheDocument();
    expect(screen.getByText(/构建常量 VITE_APP_VERSION/)).toBeInTheDocument();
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
