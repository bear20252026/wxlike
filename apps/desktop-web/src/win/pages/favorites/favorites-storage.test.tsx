/**
 * 缺口10：收藏用量口径。
 * 真实态 FavoritesStorageReal 必须明确“服务端不提供收藏用量”，
 * 不得展示 MB/GB 占用数字（storage.status 仅本机缓存字节，不是收藏占用）。
 */
import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { FavoritesStorageReal } from "./favorites-real";

describe("FavoritesStorageReal 收藏用量口径", () => {
  it("明确服务端不提供收藏容量/用量，且不渲染任何 MB/GB 数字", () => {
    render(<FavoritesStorageReal />);
    const note = screen.getByTestId("fav-storage-note");
    expect(note).toHaveTextContent(/服务端/);
    expect(note).toHaveTextContent(/未提供收藏容量\/用量/);
    expect(note.textContent).not.toMatch(/\d+(\.\d+)?\s*(MB|GB|KB|TB)/i);
  });
});
