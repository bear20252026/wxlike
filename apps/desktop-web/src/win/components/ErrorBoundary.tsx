/**
 * ErrorBoundary —— win 桌面端最外层渲染异常兜底（P3-S2 Task4）。
 *
 * 任何子树渲染抛出的异常都落到 AsyncView 的 error(fatal) 态（展示真实 message，
 * 不白屏、不吞错），并提供「重新加载」复位；可选 onError 上报。
 * 注意：它只捕获渲染期错误，事件回调 / 异步 reject 由各域 ServiceError 与 AsyncView 处理。
 */
import { Component, type ErrorInfo, type ReactNode } from "react";
import { AsyncView } from "./AsyncView";

export interface ErrorBoundaryProps {
  children: ReactNode;
  /** 自定义兜底；缺省用 AsyncView error-fatal。 */
  fallback?: (error: Error, reset: () => void) => ReactNode;
  onError?: (error: Error, info: ErrorInfo) => void;
}

interface ErrorBoundaryState {
  error: Error | null;
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    this.props.onError?.(error, info);
  }

  private reset = (): void => {
    this.setState({ error: null });
  };

  render(): ReactNode {
    const { error } = this.state;
    if (!error) return this.props.children;
    if (this.props.fallback) return this.props.fallback(error, this.reset);
    return (
      <AsyncView
        state="error-fatal"
        error={error}
        onRetry={this.reset}
        errorTitle="界面渲染异常"
        retryText="重新加载"
        testId="wx-error-boundary"
      />
    );
  }
}

export default ErrorBoundary;
