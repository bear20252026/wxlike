/**
 * 红包流程测试：
 * - 发送成功页总额来自 create 响应；
 * - 领取金额只来自 redpacket.claim 返回；
 * - 领完/过期按钮禁用并给出状态。
 */
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { RedPacketFlowPage } from "./RedPacketFlowPage";
import type { CommerceClient, RedPacket, RedPacketDetail, RedPacketClaim } from "../../service/commerce";

function stubClient(overrides: Partial<CommerceClient> = {}) {
  const packet: RedPacket = {
    packetId: "p1",
    total: { minor: "10000", currency: "CNY" },
    count: 1,
    status: "pending",
    coverId: "",
    expiresAt: "",
  };
  const detail: RedPacketDetail = { ...packet, claims: [] };
  const claim: RedPacketClaim = { packetId: "p1", amount: { minor: "888", currency: "CNY" }, claimedAt: "t" };
  return {
    walletBalance: vi.fn(),
    walletStatement: vi.fn(),
    transferPrepare: vi.fn(),
    transferCreate: vi.fn(),
    transferAccept: vi.fn(),
    transferReject: vi.fn(),
    transferGet: vi.fn(),
    redPacketCreate: vi.fn(async () => packet),
    redPacketGet: vi.fn(async () => detail),
    redPacketClaim: vi.fn(async () => claim),
    ...overrides,
  } as unknown as CommerceClient;
}

describe("RedPacketFlowPage 发送", () => {
  it("create 成功后展示服务端返回总额", async () => {
    const client = stubClient();
    render(<RedPacketFlowPage client={client} conversationId="g-1" />);
    fireEvent.change(screen.getByTestId("redpacket-amount"), { target: { value: "100" } });
    fireEvent.click(screen.getByTestId("redpacket-submit"));
    expect(await screen.findByTestId("redpacket-sent")).toBeInTheDocument();
    expect(screen.getByTestId("redpacket-created-total").textContent).toBe("¥100.00");
    expect(client.redPacketCreate).toHaveBeenCalledWith("g-1", "10000", 1, "恭喜发财，大吉大利", "");
  });

  it("缺少 conversationId 时禁用提交并提示", () => {
    const client = stubClient();
    render(<RedPacketFlowPage client={client} />);
    fireEvent.change(screen.getByTestId("redpacket-amount"), { target: { value: "100" } });
    const btn = screen.getByTestId("redpacket-submit") as HTMLButtonElement;
    expect(btn.disabled).toBe(true);
    expect(screen.getByText(/缺少会话上下文/)).toBeInTheDocument();
  });
});

describe("RedPacketFlowPage 领取", () => {
  it("领取金额只来自 claim 返回", async () => {
    const client = stubClient();
    render(<RedPacketFlowPage client={client} packetId="p1" />);
    const open = await screen.findByTestId("redpacket-open");
    expect(open).not.toBeDisabled();
    fireEvent.click(open);
    const amount = await screen.findByTestId("claim-amount");
    expect(amount.textContent).toBe("¥8.88");
    expect(client.redPacketClaim).toHaveBeenCalledWith("p1");
  });

  it("已领完时按钮禁用并显示已领完", async () => {
    const client = stubClient({
      redPacketGet: vi.fn(async () => ({
        packetId: "p1",
        total: { minor: "10000", currency: "CNY" },
        count: 1,
        status: "claimed",
        coverId: "",
        expiresAt: "",
        claims: [],
      })),
    });
    render(<RedPacketFlowPage client={client} packetId="p1" />);
    const open = await screen.findByTestId("redpacket-open");
    await waitFor(() => expect(open).toBeDisabled());
    expect(open.textContent).toContain("已被领完");
  });
});
