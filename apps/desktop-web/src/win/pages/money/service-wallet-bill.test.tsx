/**
 * 服务/钱包/账单统计页红线测试：
 * - 服务页钱包余额来自接口；无后端入口置灰并提示未接入；
 * - 钱包页零钱真实余额，零钱通等无收益率不造假、置灰；
 * - 收支统计页由真实流水聚合渲染合计（整数分）。
 */
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { ServicePage } from "./ServicePage";
import { WalletPage } from "./WalletPage";
import { BillStatsPage } from "./BillStatsPage";
import type { CommerceClient, WalletBalance, StatementPage } from "../../service/commerce";

function balanceClient(availableMinor: string): CommerceClient {
  const balance: WalletBalance = {
    currency: "CNY",
    total: { minor: availableMinor, currency: "CNY" },
    available: { minor: availableMinor, currency: "CNY" },
    locked: { minor: "0", currency: "CNY" },
  };
  return {
    walletBalance: vi.fn(async () => balance),
    walletStatement: vi.fn(),
    transferPrepare: vi.fn(),
    transferCreate: vi.fn(),
    transferAccept: vi.fn(),
    transferReject: vi.fn(),
    transferGet: vi.fn(),
    redPacketCreate: vi.fn(),
    redPacketGet: vi.fn(),
    redPacketClaim: vi.fn(),
  } as unknown as CommerceClient;
}

describe("ServicePage 服务页", () => {
  it("钱包余额来自真实接口；无后端入口置灰并提示", async () => {
    const client = balanceClient("2972");
    const onOpenWallet = vi.fn();
    render(<ServicePage client={client} onOpenWallet={onOpenWallet} />);
    await waitFor(() => expect(screen.getByTestId("service-wallet-balance").textContent).toBe("¥29.72"));

    // 信用卡还款无后端：点击出现诚实提示，不点亮跳转。
    fireEvent.click(screen.getByTestId("service-entry-信用卡还款"));
    expect(await screen.findByTestId("service-notice")).toHaveTextContent("未接入");

    // 钱包入口可跳转。
    fireEvent.click(screen.getByTestId("service-wallet"));
    expect(onOpenWallet).toHaveBeenCalledTimes(1);
  });
});

describe("WalletPage 钱包页", () => {
  it("零钱显示真实余额；零钱通等置灰且不显示伪造收益率", async () => {
    const client = balanceClient("12345");
    const onOpenBill = vi.fn();
    render(<WalletPage client={client} onOpenBill={onOpenBill} />);
    await waitFor(() => expect(screen.getByTestId("wallet-row-cash").textContent).toContain("¥123.45"));

    const lingqiantong = screen.getByTestId("wallet-row-lingqiantong") as HTMLButtonElement;
    expect(lingqiantong).toBeDisabled();
    expect(lingqiantong.textContent).toContain("未接入");
    expect(screen.queryByText(/1\.01%/)).toBeNull();

    fireEvent.click(screen.getByTestId("wallet-open-bill"));
    expect(onOpenBill).toHaveBeenCalledTimes(1);
  });
});

describe("BillStatsPage 收支统计", () => {
  it("按真实流水聚合支出/收入合计，切换方向重算", async () => {
    const page: StatementPage = {
      items: [
        { entryId: "e1", journalId: "j1", amount: { minor: "-1000", currency: "CNY" }, memo: "扫码付款", createdAt: "2026-12-01T10:00:00.000Z" },
        { entryId: "e2", journalId: "j2", amount: { minor: "2000", currency: "CNY" }, memo: "收款", createdAt: "2026-12-02T10:00:00.000Z" },
      ],
      nextCursor: null,
      hasMore: false,
    };
    const client = {
      walletStatement: vi.fn(async () => page),
    } as unknown as CommerceClient;
    render(<BillStatsPage client={client} />);

    // 默认支出方向：-1000 → ¥10.00
    await waitFor(() => expect(screen.getByTestId("stats-total").textContent).toBe("¥10.00"));
    fireEvent.click(screen.getByTestId("stats-dir-income"));
    await waitFor(() => expect(screen.getByTestId("stats-total").textContent).toBe("¥20.00"));
  });

  it("无数据显示空态，不放假柱假占比", async () => {
    const client = {
      walletStatement: vi.fn(async () => ({ items: [], nextCursor: null, hasMore: false })),
    } as unknown as CommerceClient;
    render(<BillStatsPage client={client} />);
    expect(await screen.findByTestId("stats-empty")).toBeInTheDocument();
  });
});
