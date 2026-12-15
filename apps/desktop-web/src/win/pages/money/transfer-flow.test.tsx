/**
 * 转账流程组件测试：
 * - 确认页收款人/金额来自 transfer.prepare 返回的 draft；
 * - create 失败重试复用同一 idempotency_key；
 * - 余额不足时按钮禁用并展示真实可用余额。
 */
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { TransferFlowPage, type MoneyPayee } from "./TransferFlowPage";
import type { CommerceClient, Transfer, TransferDraft, WalletBalance } from "../../service/commerce";
import { ServiceError } from "../../service/errors";

const payees: MoneyPayee[] = [{ userId: "bob", name: "Bob", remark: "同事" }];

function draft(over: Partial<TransferDraft> = {}): TransferDraft {
  return {
    senderId: "me",
    payeeId: "bob",
    amount: { minor: "3000", currency: "CNY" },
    memo: "",
    nonce: "n1",
    expiresAt: "2026-12-12T12:00:00Z",
    confirmationToken: "tok-1",
    ...over,
  };
}

function transfer(over: Partial<Transfer> = {}): Transfer {
  return {
    transferId: "t1",
    senderId: "me",
    payeeId: "bob",
    amount: { minor: "3000", currency: "CNY" },
    memo: "",
    status: "pending",
    expiresAt: "",
    ...over,
  };
}

function stubClient(overrides: Partial<CommerceClient> = {}) {
  const balance: WalletBalance = {
    currency: "CNY",
    total: { minor: "100000", currency: "CNY" },
    available: { minor: "100000", currency: "CNY" },
    locked: { minor: "0", currency: "CNY" },
  };
  const client = {
    walletBalance: vi.fn(async () => balance),
    walletStatement: vi.fn(),
    transferPrepare: vi.fn(async () => draft()),
    transferCreate: vi.fn(async () => transfer()),
    transferAccept: vi.fn(),
    transferReject: vi.fn(),
    transferGet: vi.fn(),
    redPacketCreate: vi.fn(),
    redPacketGet: vi.fn(),
    redPacketClaim: vi.fn(),
    ...overrides,
  } as unknown as CommerceClient;
  return client;
}

function enterAmount(keys: string[]) {
  for (const k of keys) fireEvent.click(screen.getByTestId(`key-${k}`));
}

describe("TransferFlowPage", () => {
  it("prepare 返回 draft 驱动确认页；create 重试复用同一幂等键", async () => {
    const createMock = vi
      .fn()
      .mockRejectedValueOnce(
        new ServiceError({ code: "CONFLICT", message: "INSUFFICIENT_FUNDS (409)", actionId: "transfer.create", requestId: "r1" }),
      )
      .mockResolvedValueOnce(transfer());
    const client = stubClient({ transferCreate: createMock });

    render(<TransferFlowPage client={client} payees={payees} myUserId="me" />);

    // 选择收款人 → 金额页
    fireEvent.click(screen.getByTestId("payee-bob"));
    expect(await screen.findByTestId("transfer-keypad")).toBeInTheDocument();

    enterAmount(["3", "0"]); // ¥30.00
    fireEvent.click(screen.getByTestId("transfer-submit"));

    // 确认页：金额/收款人来自 prepare draft
    const confirmAmount = await screen.findByTestId("confirm-amount");
    expect(confirmAmount.textContent).toBe("30.00");
    expect(screen.getByTestId("confirm-payee").textContent).toContain("Bob");
    expect(client.transferPrepare).toHaveBeenCalledWith("bob", "3000", "");

    // 第一次 create 失败（余额不足），不换键
    fireEvent.click(screen.getByTestId("confirm-create"));
    await waitFor(() => expect(createMock).toHaveBeenCalledTimes(1));
    expect(screen.getByTestId("confirm-error")).toBeInTheDocument();

    // 重试：同一 idempotency_key
    fireEvent.click(screen.getByTestId("confirm-create"));
    await waitFor(() => expect(createMock).toHaveBeenCalledTimes(2));
    const key1 = createMock.mock.calls[0][2] as string;
    const key2 = createMock.mock.calls[1][2] as string;
    expect(key1).toBe(key2);
    expect(key1).toBeTruthy();

    // 结果页
    expect(await screen.findByTestId("transfer-result-status")).toBeInTheDocument();
  });

  it("余额不足时转账按钮禁用并显示真实可用余额", async () => {
    const client = stubClient({
      walletBalance: vi.fn(async () => ({
        currency: "CNY",
        total: { minor: "100", currency: "CNY" },
        available: { minor: "100", currency: "CNY" }, // ¥1.00
        locked: { minor: "0", currency: "CNY" },
      })),
    });
    render(<TransferFlowPage client={client} payees={payees} myUserId="me" />);
    fireEvent.click(screen.getByTestId("payee-bob"));
    await screen.findByTestId("transfer-keypad");

    enterAmount(["5", "0"]); // ¥50.00 > ¥1.00
    await waitFor(() => expect(screen.getByTestId("transfer-insufficient")).toBeInTheDocument());
    expect(screen.getByTestId("transfer-insufficient").textContent).toContain("¥1.00");
    const btn = screen.getByTestId("transfer-submit") as HTMLButtonElement;
    expect(btn.disabled).toBe(true);
  });

  it("自转被前置拦截", async () => {
    const client = stubClient();
    render(<TransferFlowPage client={client} payees={[{ userId: "me", name: "我" }]} myUserId="me" />);
    fireEvent.click(screen.getByTestId("payee-me"));
    await screen.findByTestId("transfer-keypad");
    enterAmount(["1"]);
    fireEvent.click(screen.getByTestId("transfer-submit"));
    expect(await screen.findByText("不能给自己转账")).toBeInTheDocument();
    expect(client.transferPrepare).not.toHaveBeenCalled();
  });
});
