/**
 * P0 回归（macOS）：紧凑档左侧 .wx-rail 不得吞掉双指横滑返回手势。
 * installSwipeBack 监听挂在 window（冒泡阶段），Rail 是普通 flex 子项、不拦截 wheel；
 * 本测试在 Rail 按钮目标上派发横向 wheel，断言仍触发 go("/chats")。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";

const goMock = vi.fn();

vi.mock("../platform", () => ({
  isMac: true,
  isHost: false,
  isTauri: () => false,
}));
vi.mock("../router", () => ({
  go: (...args: unknown[]) => goMock(...args),
}));

import { installSwipeBack } from "./swipe";

function dispatchWheelOn(target: HTMLElement, deltaX: number, deltaY: number) {
  const ev = new Event("wheel", { bubbles: true, cancelable: true }) as WheelEvent;
  Object.defineProperty(ev, "deltaX", { value: deltaX });
  Object.defineProperty(ev, "deltaY", { value: deltaY });
  target.dispatchEvent(ev);
}

beforeEach(() => {
  goMock.mockClear();
  window.location.hash = "#/chats/c1";
});

describe("macOS 紧凑 Rail 与滑动返回", () => {
  it("在 .wx-rail__item 上双指右滑仍触发返回 /chats（Rail 不拦截）", () => {
    const railBtn = document.createElement("button");
    railBtn.className = "wx-rail__item";
    railBtn.setAttribute("aria-label", "聊天");
    document.body.appendChild(railBtn);

    installSwipeBack();
    // 累计超过 THRESHOLD=72。
    dispatchWheelOn(railBtn, 40, 0);
    dispatchWheelOn(railBtn, 40, 0);

    expect(goMock).toHaveBeenCalledWith("/chats");
    railBtn.remove();
  });

  it("纵向主导的 wheel 不触发返回（不影响 Rail 纵向滚动）", () => {
    const railBtn = document.createElement("button");
    railBtn.className = "wx-rail__item";
    document.body.appendChild(railBtn);

    installSwipeBack();
    dispatchWheelOn(railBtn, 10, 60);
    dispatchWheelOn(railBtn, 10, 60);

    expect(goMock).not.toHaveBeenCalled();
    railBtn.remove();
  });
});
