/**
 * 我的红包封面：默认封面 / 领取空态 / 相册 action sheet / 本地预览 + 明确不支持跨端保存。
 */
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { RedPacketCoversPage } from "./RedPacketCoversPage";

describe("RedPacketCoversPage", () => {
  let createObjectURL: ReturnType<typeof vi.fn>;
  let revokeObjectURL: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    createObjectURL = vi.fn(() => "blob:mock-url");
    revokeObjectURL = vi.fn();
    vi.stubGlobal("URL", { ...URL, createObjectURL, revokeObjectURL });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("默认封面可使用，领取区为空态", () => {
    render(<RedPacketCoversPage />);
    expect(screen.getByTestId("cover-default")).toBeInTheDocument();
    expect(screen.getByTestId("cover-use-default")).toBeInTheDocument();
    expect(screen.getByTestId("covers-empty").textContent).toContain("暂无更多封面");
  });

  it("相册选择后仅本地预览并明确暂不支持跨端保存", async () => {
    render(<RedPacketCoversPage />);
    fireEvent.click(screen.getByTestId("covers-make"));
    expect(screen.getByTestId("covers-sheet")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("covers-pick-album"));

    const input = screen.getByTestId("covers-file-input") as HTMLInputElement;
    const file = new File(["fake"], "cover.png", { type: "image/png" });
    fireEvent.change(input, { target: { files: [file] } });

    await waitFor(() => expect(screen.getByTestId("covers-local-preview")).toBeInTheDocument());
    expect(createObjectURL).toHaveBeenCalledWith(file);
    expect(screen.getByText(/暂不支持跨端保存/)).toBeInTheDocument();
    // 保存按钮禁用，不伪造上传成功
    const saveBtn = screen.getByRole("button", { name: "暂不支持保存" }) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);
  });

  it("已失效封面灰显且不可使用", () => {
    render(
      <RedPacketCoversPage
        covers={[
          { id: "default", name: "默认封面", status: "active" },
          { id: "old", name: "旧封面", status: "expired" },
        ]}
      />,
    );
    expect(screen.getByTestId("cover-old")).toHaveStyle({ opacity: "0.45" });
    expect(screen.getByRole("button", { name: "已失效" })).toBeDisabled();
  });
});
