/**
 * 聊天资金卡：转账收款人收款/拒绝、红包领取（金额取 claim 返回）。
 */
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { MoneyChatCard } from "./money-card";
import type { CommerceClient, Transfer, RedPacketClaim } from "../../service/commerce";

function stubClient(overrides: Partial<CommerceClient> = {}) {
  const accepted: Transfer = {
    transferId: "t1",
    senderId: "a",
    payeeId: "me",
    amount: { minor: "3000", currency: "CNY" },
    memo: "",
    status: "accepted",
    expiresAt: "",
  };
  const claim: RedPacketClaim = { packetId: "p1", amount: { minor: "666", currency: "CNY" }, claimedAt: "t" };
  return {
    walletBalance: vi.fn(),
    walletStatement: vi.fn(),
    transferPrepare: vi.fn(),
    transferCreate: vi.fn(),
    transferAccept: vi.fn(async () => accepted),
    transferReject: vi.fn(),
    transferGet: vi.fn(),
    redPacketCreate: vi.fn(),
    redPacketGet: vi.fn(),
    redPacketClaim: vi.fn(async () => claim),
    ...overrides,
  } as unknown as CommerceClient;
}

describe("MoneyChatCard 转账", () => {
  it("收款人可见收款/拒绝，收款后状态更新为已收款", async () => {
    const client = stubClient();
    render(
      <MoneyChatCard
        kind="transfer"
        myUserId="me"
        client={client}
        body={{ kind: "transfer", transfer_id: "t1", payee_id: "me", status: "pending", amount: { minor: "3000", currency: "CNY" } }}
      />,
    );
    expect(screen.getByTestId("money-card-accept")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("money-card-accept"));
    await waitFor(() => expect(client.transferAccept).toHaveBeenCalledWith("t1"));
    await waitFor(() => expect(screen.getByTestId("money-card-status").textContent).toContain("已收款"));
  });

  it("非收款人不显示收款按钮", () => {
    const client = stubClient();
    render(
      <MoneyChatCard
        kind="transfer"
        myUserId="other"
        client={client}
        body={{ kind: "transfer", transfer_id: "t1", payee_id: "me", status: "pending", amount: { minor: "3000", currency: "CNY" } }}
      />,
    );
    expect(screen.queryByTestId("money-card-accept")).not.toBeInTheDocument();
  });
});

describe("MoneyChatCard 红包", () => {
  it("领取后展示 claim 返回金额", async () => {
    const client = stubClient();
    render(
      <MoneyChatCard
        kind="redpacket"
        myUserId="me"
        client={client}
        body={{ kind: "redpacket", packet_id: "p1", status: "pending", amount: { minor: "10000", currency: "CNY" } }}
      />,
    );
    fireEvent.click(screen.getByTestId("money-card-claim"));
    await waitFor(() => expect(client.redPacketClaim).toHaveBeenCalledWith("p1"));
    await waitFor(() => expect(screen.getByTestId("money-card-status").textContent).toContain("¥6.66"));
  });
});
