/**
 * 第四轮第 2 项：业务页 resume 接线单测。
 * 用真实的 shell/resume-registry（挂载即注册），通过 notifyResume 触发，
 * 验证钱包页/视频页复用挂载时的同一批请求函数重拉；失败在页面内可见且不清空旧数据。
 */
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { notifyResume, __resetResumeRegistryForTests } from "../shell/resume-registry";
import { WalletPage } from "./commerce/WalletPage";
import type { Account, WalletPorts } from "./commerce/model";
import { ChannelsPage } from "./video/ChannelsPage";
import type { LiveState, VideoPorts } from "./video/model";

const fakeAccount: Account = {
  account_id: "wallet",
  kind: "virtual",
  label: "零钱",
  currency: "CNY",
  balance_minor: 100,
};

const fakeLiveState: LiveState = { channel: "main", live: false, viewers: 0 };

function walletPorts(overrides: Partial<WalletPorts> = {}): WalletPorts {
  return {
    accounts: vi.fn(async () => [fakeAccount]),
    ledger: vi.fn(async () => ({ items: [], next_cursor: null })),
    ...overrides,
  } as unknown as WalletPorts;
}

function videoPorts(overrides: Partial<VideoPorts> = {}): VideoPorts {
  return {
    feed: vi.fn(async () => []),
    liveState: vi.fn(async () => fakeLiveState),
    ...overrides,
  } as unknown as VideoPorts;
}

beforeEach(() => {
  __resetResumeRegistryForTests();
});

afterEach(() => {
  cleanup();
  __resetResumeRegistryForTests();
  vi.restoreAllMocks();
});

describe("WalletPage — resume 重拉", () => {
  it("notifyResume 后复用 refresh 重拉 balance 与 ledger（不另造请求）", async () => {
    const accounts = vi.fn(async () => [fakeAccount]);
    const ledger = vi.fn(async () => ({ items: [], next_cursor: null }));
    render(<WalletPage ports={walletPorts({ accounts, ledger })} />);

    await waitFor(() => expect(accounts).toHaveBeenCalledTimes(1));
    expect(ledger).toHaveBeenCalledTimes(1);

    await notifyResume({ refetch: ["wallet.balance.get", "wallet.ledger.page"], reason: "stream_reset" });

    await waitFor(() => expect(accounts).toHaveBeenCalledTimes(2));
    expect(ledger).toHaveBeenCalledTimes(2);
  });

  it("resume 刷新失败：页面内 Banner 可见，且保留已有余额数据（先成功再替换）", async () => {
    const accounts = vi
      .fn()
      .mockResolvedValueOnce([fakeAccount])
      .mockRejectedValueOnce(new Error("核心进程重启中"));
    render(<WalletPage ports={walletPorts({ accounts })} />);

    await waitFor(() => expect(accounts).toHaveBeenCalledTimes(1));
    expect(screen.getByTestId("balance-wallet")).toHaveTextContent("¥1.00");

    await notifyResume({ refetch: ["wallet.balance.get"], reason: "journal_lost" });

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("核心进程重启中"));
    // 失败不清空：旧余额仍在。
    expect(screen.getByTestId("balance-wallet")).toHaveTextContent("¥1.00");
  });
});

describe("ChannelsPage — resume 重拉", () => {
  it("notifyResume 后重拉 video.feed 与直播状态", async () => {
    const feed = vi.fn(async () => []);
    const liveState = vi.fn(async () => fakeLiveState);
    render(<ChannelsPage ports={videoPorts({ feed, liveState })} />);

    await waitFor(() => expect(feed).toHaveBeenCalledTimes(1));
    expect(liveState).toHaveBeenCalledTimes(1);

    await notifyResume({ refetch: ["video.feed"], reason: "stream_reset" });

    await waitFor(() => expect(feed).toHaveBeenCalledTimes(2));
    expect(liveState).toHaveBeenCalledTimes(2);
  });
});
