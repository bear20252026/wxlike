/**
 * 付款码/收款码/转账方式 红线测试：
 * - 无服务端 ticket 时绝不渲染静态条码/二维码（无 canvas/img 假码）；
 * - 付款码零钱余额来自真实 walletBalance；刷新/更改禁用；
 * - 收款码姓名脱敏、头像真实渲染，缺失即空态；保存禁用；
 * - 银行卡/手机号转账无能力时只展示缺失层，不出现造假成功。
 */
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { PayCodePage } from "./PayCodePage";
import { ReceiveCodePage, maskDisplayName } from "./ReceiveCodePage";
import { TransferMethodPage } from "./TransferMethodPage";
import type { CommerceClient, WalletBalance } from "../../service/commerce";

function balanceClient(availableMinor: string): CommerceClient {
  const balance: WalletBalance = {
    currency: "CNY",
    total: { minor: availableMinor, currency: "CNY" },
    available: { minor: availableMinor, currency: "CNY" },
    locked: { minor: "0", currency: "CNY" },
  };
  return { walletBalance: vi.fn(async () => balance) } as unknown as CommerceClient;
}

describe("PayCodePage 付款码", () => {
  it("无 paycode token 时显示占位、不画假码；零钱余额真实；刷新禁用", async () => {
    render(<PayCodePage client={balanceClient("88800")} />);
    expect(await screen.findByTestId("paycode-placeholder")).toBeInTheDocument();
    await waitFor(() => expect(screen.getByTestId("paycode-balance").textContent).toContain("¥888.00"));
    expect(screen.getByTestId("paycode-refresh")).toBeDisabled();
    expect(screen.getByTestId("paycode-change-method")).toBeDisabled();
    // 不允许任何静态码图形（canvas 或 img）。
    expect(document.querySelectorAll("canvas,img").length).toBe(0);
  });
});

describe("ReceiveCodePage 收款码", () => {
  it("无账户资料时显示空态，码区占位且保存禁用", () => {
    render(<ReceiveCodePage />);
    expect(screen.getByTestId("receive-name").textContent).toBe("账户昵称未获取");
    expect(screen.getByTestId("receive-qr-placeholder")).toBeInTheDocument();
    expect(screen.getByTestId("receive-action-save")).toBeDisabled();
    expect(document.querySelectorAll("canvas,img").length).toBe(0);
  });

  it("姓名脱敏、真实头像渲染，但仍不生成假二维码", () => {
    render(<ReceiveCodePage account={{ displayName: "Bear博", avatar: "data:image/png;base64,AAAA" }} />);
    expect(screen.getByTestId("receive-name").textContent).toBe("Be**博");
    expect(screen.getByTestId("receive-avatar")).toBeInTheDocument();
    expect(screen.getByTestId("receive-qr-placeholder")).toBeInTheDocument();
    expect(document.querySelectorAll("canvas").length).toBe(0);
  });

  it("maskDisplayName 规则", () => {
    expect(maskDisplayName("Bear博")).toBe("Be**博");
    expect(maskDisplayName("张三")).toBe("张*");
    expect(maskDisplayName("A")).toBe("A");
    expect(maskDisplayName("")).toBe("");
  });
});

describe("TransferMethodPage 转账方式", () => {
  it("向银行卡转账只展示缺失契约层，不造假成功", async () => {
    render(<TransferMethodPage />);
    fireEvent.click(screen.getByTestId("method-bank"));
    const panel = await screen.findByTestId("transfer-method-missing");
    expect(panel.textContent).toContain("向银行卡转账 · 未接入");
    expect(panel.textContent).toContain("bank.transfer.prepare");
    expect(screen.queryByText(/转账成功/)).toBeNull();
    fireEvent.click(screen.getByTestId("transfer-method-missing-ok"));
    await waitFor(() => expect(screen.queryByTestId("transfer-method-missing")).toBeNull());
  });

  it("向手机号转账与手机号收款设置均展示缺失层", async () => {
    render(<TransferMethodPage />);
    fireEvent.click(screen.getByTestId("method-phone"));
    expect(await screen.findByTestId("transfer-method-missing")).toHaveTextContent("向手机号转账 · 未接入");
    fireEvent.click(screen.getByTestId("transfer-method-missing-ok"));

    fireEvent.click(screen.getByTestId("method-phone-setting"));
    expect(await screen.findByTestId("transfer-method-missing")).toHaveTextContent("手机号收款设置 · 未接入");
  });
});
