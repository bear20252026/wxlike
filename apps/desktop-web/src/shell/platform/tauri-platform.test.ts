import { afterEach, describe, expect, it, vi } from "vitest";
import {
  ACTIONS,
  domainError,
  fail,
  ok,
  type CoreCapabilities,
  type CoreHandle,
} from "../core-contract";
import { createTauriPlatform, type TauriPlatformPort } from "./tauri-platform";
import type { PlatformResult } from "./port";
import { setLockStateSource } from "../lock-policy";

interface FakeCore {
  core: CoreHandle;
  dispatch: ReturnType<typeof vi.fn>;
  capabilities: ReturnType<typeof vi.fn>;
}

function makeCore(options: {
  dispatch?: ReturnType<typeof vi.fn>;
  capabilities?: Partial<CoreCapabilities>;
} = {}): FakeCore {
  const dispatch =
    options.dispatch ?? vi.fn(async () => ok({}));
  const capabilities = vi.fn(async () => ({
    contract_version: "test",
    transport: "tauri" as const,
    actions: [],
    qr_login: false,
    secrets_os_backed: false,
    sync_range: false,
    ...options.capabilities,
  }));
  const core = {
    dispatch,
    capabilities,
    subscribe: vi.fn(() => () => undefined),
  } as unknown as CoreHandle;
  return { core, dispatch, capabilities };
}

describe("createTauriPlatform 能力派生", () => {
  it("探测完成前全部 supported:false 且原因固定，secrets 不报 os_keychain", () => {
    const { core } = makeCore();
    const platform = createTauriPlatform(core);
    const caps = platform.capabilities();
    expect(caps.kind).toBe("tauri");
    expect(caps.window_controls.supported).toBe(false);
    expect(caps.window_controls.reason).toBe("尚未探测核心能力");
    expect(caps.tray.supported).toBe(false);
    expect(caps.files.supported).toBe(false);
    expect(caps.secrets).toEqual({ supported: false, storage: "none", reason: "尚未探测核心能力" });
  });

  it("refresh 后从 core_capabilities.platform 派生；secrets_os_backed=true 才是 os_keychain", async () => {
    const { core } = makeCore({
      capabilities: {
        platform: {
          window_controls: true,
          tray: false,
          notifications: true,
          autostart: true,
          global_shortcuts: true,
          secrets_os_backed: true,
          file_picker: true,
          clipboard: true,
          screenshot: false,
        },
      },
    });
    const platform = createTauriPlatform(core);
    const caps = await platform.refreshCapabilities();
    expect(caps.window_controls.supported).toBe(true);
    expect(caps.tray.supported).toBe(false);
    expect(caps.tray.reason).toContain("不可用");
    expect(caps.files.supported).toBe(true);
    expect(caps.screenshot.supported).toBe(false);
    expect(caps.secrets).toEqual({ supported: true, storage: "os_keychain" });
  });

  it("secrets_os_backed=false 时如实报 none，不冒充钥匙串", async () => {
    const { core } = makeCore({ capabilities: { platform: { secrets_os_backed: false } } });
    const platform = createTauriPlatform(core);
    const caps = await platform.refreshCapabilities();
    expect(caps.secrets.supported).toBe(false);
    expect(caps.secrets.storage).toBe("none");
  });
});

describe("createTauriPlatform dispatch 映射", () => {
  it("window.minimize 走 platform.window.minimize 并把 ok 映射回 PlatformResult", async () => {
    const { core, dispatch } = makeCore({
      dispatch: vi.fn(async (request) =>
        request.action_id === ACTIONS.platformWindowMinimize ? ok({ minimized: true }) : ok({}),
      ),
    });
    const platform = createTauriPlatform(core);
    const result = await platform.window.minimize();
    expect(result.ok).toBe(true);
    expect(dispatch).toHaveBeenCalledWith(
      expect.objectContaining({ action_id: ACTIONS.platformWindowMinimize }),
    );
  });

  it.each([
    ["NOT_IMPLEMENTED", "UNSUPPORTED"],
    ["DEPENDENCY_UNAVAILABLE", "UNSUPPORTED"],
    ["CANCELLED", "CANCELLED"],
    ["FORBIDDEN", "DENIED"],
  ] as const)("桥错误 %s 映射为平台 %s 并携带 message", async (code, expected) => {
    const { core } = makeCore({
      dispatch: vi.fn(async () => fail(domainError(code, "桥返回的原始消息"))),
    });
    const platform = createTauriPlatform(core);
    const result = await platform.window.close();
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.code).toBe(expected);
      expect(result.message).toBe("桥返回的原始消息");
    }
  });

  it("clipboard.writeText 以 platform.clipboard.write 发送 text 参数", async () => {
    const { core, dispatch } = makeCore();
    const platform = createTauriPlatform(core);
    await platform.clipboard.writeText("hello");
    expect(dispatch).toHaveBeenCalledWith(
      expect.objectContaining({
        action_id: ACTIONS.platformClipboardWrite,
        params: { text: "hello" },
      }),
    );
  });

  it("files.open 映射文件 DTO，bytes() 经 platform.file.read_chunk 分块读取", async () => {
    const { core, dispatch } = makeCore({
      dispatch: vi.fn(async (request) => {
        if (request.action_id === ACTIONS.platformFilePick) {
          return ok({
            files: [
              { name: "a.txt", size: 3, type: "text/plain", last_modified: 1, path: "/tmp/a.txt" },
            ],
          });
        }
        if (request.action_id === ACTIONS.platformFileReadChunk) {
          return ok({ base64: btoa("abc"), eof: true });
        }
        return ok({});
      }),
    });
    const platform = createTauriPlatform(core);
    const picked = await platform.files.open();
    expect(picked.ok).toBe(true);
    if (!picked.ok) return;
    expect(picked.value).toHaveLength(1);
    const file = picked.value[0]!;
    expect(file.name).toBe("a.txt");
    expect(file.path).toBe("/tmp/a.txt");
    const bytes = await file.bytes();
    expect(new TextDecoder().decode(bytes)).toBe("abc");
    expect(dispatch).toHaveBeenCalledWith(
      expect.objectContaining({
        action_id: ACTIONS.platformFileReadChunk,
        params: { path: "/tmp/a.txt", offset: 0, length: 3 },
      }),
    );
  });

  it("screenshot 契约无 action：直接 UNSUPPORTED，不发任何 dispatch", async () => {
    const { core, dispatch } = makeCore();
    const platform = createTauriPlatform(core);
    const result = await platform.screenshot.capture();
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.code).toBe("UNSUPPORTED");
    expect(dispatch).not.toHaveBeenCalled();
  });

  it("通知权限查询在桥 NOT_IMPLEMENTED 时如实返回 unsupported", async () => {
    const { core } = makeCore({
      dispatch: vi.fn(async () => fail(domainError("NOT_IMPLEMENTED", "未实现"))),
    });
    const platform = createTauriPlatform(core);
    expect(await platform.notifications.permission()).toBe("unsupported");
  });
});

describe("createTauriPlatform 锁定态前置策略（镜像 lock-policy）", () => {
  afterEach(() => setLockStateSource(null));

  it("锁定时 clipboard.write 直接 DENIED、不发 dispatch，文案带解锁", async () => {
    const { core, dispatch } = makeCore();
    setLockStateSource(() => true);
    const platform = createTauriPlatform(core);
    const result = await platform.clipboard.writeText("x");
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.code).toBe("DENIED");
      expect(result.message).toContain("解锁");
      expect(result.message).toContain("剪贴板");
    }
    expect(dispatch).not.toHaveBeenCalled();
  });

  it("锁定时 files/secrets/notification.show 前置 deny 不发 dispatch", async () => {
    const cases: Array<{ name: string; run: (p: TauriPlatformPort) => Promise<PlatformResult<unknown>> }> = [
      { name: "files.open", run: (p) => p.files.open() },
      { name: "secrets.get", run: (p) => p.secrets.get("k") },
      { name: "notifications.show", run: (p) => p.notifications.show({ title: "t", body: "b" }) },
    ];
    for (const item of cases) {
      const { core, dispatch } = makeCore();
      setLockStateSource(() => true);
      const platform = createTauriPlatform(core);
      const result = await item.run(platform);
      expect(result.ok, item.name).toBe(false);
      if (!result.ok) {
        expect(result.code, item.name).toBe("DENIED");
        expect(result.message, item.name).toContain("解锁");
      }
      expect(dispatch, item.name).not.toHaveBeenCalled();
      setLockStateSource(null);
    }
  });

  it("锁定时 window.minimize 与 tray.setBadge 仍放行（allow）", async () => {
    const { core, dispatch } = makeCore();
    setLockStateSource(() => true);
    const platform = createTauriPlatform(core);
    const win = await platform.window.minimize();
    expect(win.ok).toBe(true);
    const badge = await platform.tray.setBadge(3);
    expect(badge.ok).toBe(true);
    expect(dispatch).toHaveBeenCalledTimes(2);
  });

  it("allow 动作桥回 FORBIDDEN：按 DENIED + 原文案返回并 console.warn 策略漂移", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const { core } = makeCore({
      dispatch: vi.fn(async () => fail(domainError("FORBIDDEN", "后端拒绝该窗口操作"))),
    });
    setLockStateSource(() => true);
    const platform = createTauriPlatform(core);
    const result = await platform.window.close();
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.code).toBe("DENIED");
      expect(result.message).toBe("后端拒绝该窗口操作");
    }
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("漂移"));
    warn.mockRestore();
  });

  it("未锁定时 clipboard.write 正常 dispatch（不拦截）", async () => {
    const { core, dispatch } = makeCore();
    setLockStateSource(() => false);
    const platform = createTauriPlatform(core);
    const result = await platform.clipboard.writeText("x");
    expect(result.ok).toBe(true);
    expect(dispatch).toHaveBeenCalled();
  });
});
