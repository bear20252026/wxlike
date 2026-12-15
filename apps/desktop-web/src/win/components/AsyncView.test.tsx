/**
 * AsyncView 八态 + ErrorBoundary 单测（P3-S2 Task4）。
 * 错误码只消费既有 ServiceError，不另立错误模型；这里锁定 8 个互斥视图状态与
 * 「渲染异常落 error-fatal 而不是白屏」。
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { AsyncView, classifyAsyncError } from "./AsyncView";
import { ErrorBoundary } from "./ErrorBoundary";
import { ServiceError, type ServiceErrorCode } from "../service";

function se(code: ServiceErrorCode, retryable?: boolean): ServiceError {
  return new ServiceError({ code, message: `msg-${code}`, actionId: "test.action", requestId: "req-1", retryable });
}

function stateOf(container: HTMLElement): string | null {
  return container.querySelector("[data-async-state]")?.getAttribute("data-async-state") ?? null;
}

describe("AsyncView 八态", () => {
  it("loading / empty / ready", () => {
    const { container: c1 } = render(<AsyncView loading />);
    expect(stateOf(c1)).toBe("loading");

    const { container: c2 } = render(<AsyncView isEmpty emptyText="暂无数据" />);
    expect(stateOf(c2)).toBe("empty");
    expect(screen.getByText("暂无数据")).toBeInTheDocument();

    const { container: c3 } = render(<AsyncView>ready-content</AsyncView>);
    expect(stateOf(c3)).toBeNull();
    expect(screen.getByText("ready-content")).toBeInTheDocument();
  });

  it("offline 给重试并展示真实错误码", () => {
    const { container } = render(
      <AsyncView error={se("OFFLINE")} onRetry={() => {}} />,
    );
    expect(stateOf(container)).toBe("offline");
    expect(container.querySelector("[data-error-code='OFFLINE']")).not.toBeNull();
    expect(screen.getByRole("button", { name: "重试" })).toBeInTheDocument();
  });

  it("unauthorized 给重新登录", () => {
    const { container } = render(
      <AsyncView error={se("FORBIDDEN")} onReauth={() => {}} />,
    );
    expect(stateOf(container)).toBe("unauthorized");
    expect(container.querySelector("[data-error-code='FORBIDDEN']")).not.toBeNull();
    expect(screen.getByRole("button", { name: "重新登录" })).toBeInTheDocument();
  });

  it("unsupported 明确不可用且不放假成功按钮", () => {
    const { container } = render(<AsyncView error={se("NOT_IMPLEMENTED")} />);
    expect(stateOf(container)).toBe("unsupported");
    expect(screen.getByText(/当前版本暂不支持/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "重试" })).toBeNull();
  });

  it("error-retryable 给重试；error-fatal 不伪装可重试", () => {
    const { container: c1 } = render(
      <AsyncView error={se("INTERNAL", true)} onRetry={() => {}} />,
    );
    expect(stateOf(c1)).toBe("error-retryable");
    expect(screen.getByRole("button", { name: "重试" })).toBeInTheDocument();

    const { container: c2 } = render(<AsyncView error={se("INTERNAL", false)} />);
    expect(stateOf(c2)).toBe("error-fatal");
    // 仅在 c2 容器内断言无重试按钮，避免上一个 render 的按钮串扰。
    expect(c2.querySelector("button")).toBeNull();
  });

  it("classifyAsyncError 覆盖错误类映射，非 ServiceError 落 fatal", () => {
    expect(classifyAsyncError(se("UNAUTHENTICATED"))).toBe("unauthorized");
    expect(classifyAsyncError(se("NOT_IMPLEMENTED"))).toBe("unsupported");
    expect(classifyAsyncError(se("OFFLINE"))).toBe("offline");
    expect(classifyAsyncError(se("INTERNAL", true))).toBe("error-retryable");
    expect(classifyAsyncError(se("INTERNAL", false))).toBe("error-fatal");
    expect(classifyAsyncError(new Error("boom"))).toBe("error-fatal");
  });
});

describe("ErrorBoundary", () => {
  afterEach(() => vi.restoreAllMocks());

  it("子树渲染异常落到 error-fatal，不白屏", () => {
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    function Boom(): never {
      throw new Error("render-boom");
    }
    const { container } = render(
      <ErrorBoundary>
        <Boom />
      </ErrorBoundary>,
    );
    expect(container.querySelector("[data-async-state='error-fatal']")).not.toBeNull();
    expect(screen.getByText("界面渲染异常")).toBeInTheDocument();
    expect(screen.getByText(/render-boom/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "重新加载" })).toBeInTheDocument();
    spy.mockRestore();
  });
});
