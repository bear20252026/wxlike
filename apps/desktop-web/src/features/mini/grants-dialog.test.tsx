/**
 * 第八轮：mini.grants 授权面板最小单测。
 * 真实 resume-registry：面板挂载即注册 "mini-grants-panel"，notifyResume 后复用
 * 同一个 loadGrants 重拉；失败显示原因且不渲染空列表冒充“没有授权”。
 */
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GrantsDialog } from "./GrantsDialog";
import type { MiniAppRecord, MiniGrant, MiniPorts } from "./model";
import { __resetResumeRegistryForTests, notifyResume } from "../../shell/resume-registry";

const app: MiniAppRecord = {
  app_id: "app-1",
  name: "测试小程序",
  origins: ["https://example.com"],
};

const grant: MiniGrant = {
  app_id: "app-1",
  scopes: ["profile.read", "media.upload"],
  granted_at: 1_700_000_000,
};

function fakePorts(grants: MiniPorts["grants"]): MiniPorts {
  return {
    list: vi.fn(async () => []),
    releases: vi.fn(async () => []),
    install: vi.fn(async () => ({ installed_version: "1.0.0" })),
    grants,
    grant: vi.fn(async () => grant),
    revoke: vi.fn(async () => undefined),
    uninstall: vi.fn(async () => undefined),
  };
}

afterEach(() => {
  cleanup();
  __resetResumeRegistryForTests();
  vi.restoreAllMocks();
});

describe("GrantsDialog — mini.grants 入口与 resume", () => {
  it("打开即按 app_id 拉取并列出真实 scope；resume 复用同一函数重拉", async () => {
    const grantsSpy = vi.fn(async () => [grant]);
    render(<GrantsDialog ports={fakePorts(grantsSpy)} app={app} onClose={() => undefined} />);

    await waitFor(() => expect(screen.getByTestId("mini-grants-list")).toBeInTheDocument());
    expect(grantsSpy).toHaveBeenCalledWith("app-1");
    expect(screen.getAllByTestId("mini-grant-scope").map((node) => node.textContent)).toEqual([
      "profile.read",
      "media.upload",
    ]);
    expect(screen.getByTestId("mini-grant-item")).toHaveTextContent("1700000000");

    await act(async () => {
      await notifyResume({ refetch: ["mini.grants"], reason: "stream_reset" });
    });
    expect(grantsSpy).toHaveBeenCalledTimes(2);
    expect(grantsSpy).toHaveBeenLastCalledWith("app-1");
  });

  it("拉取失败：显示错误原因，不渲染空列表冒充“没有授权”", async () => {
    const grantsSpy = vi.fn(async () => {
      throw new Error("mini.grants 接口未挂载");
    });
    render(<GrantsDialog ports={fakePorts(grantsSpy)} app={app} onClose={() => undefined} />);

    expect(await screen.findByRole("alert")).toHaveTextContent("mini.grants 接口未挂载");
    expect(screen.queryByTestId("mini-grants-list")).not.toBeInTheDocument();
  });

  it("成功但无授权：显示真实空状态", async () => {
    const grantsSpy = vi.fn(async () => []);
    render(<GrantsDialog ports={fakePorts(grantsSpy)} app={app} onClose={() => undefined} />);

    expect(await screen.findByText("该应用暂无已授予权限")).toBeInTheDocument();
    expect(screen.queryByTestId("mini-grants-list")).not.toBeInTheDocument();
  });
});
