import { describe, expect, it } from "vitest";
import { mergeMessages, normalizeMessage } from "./normalize";
import { ServiceError } from "./errors";
import type { ChatMessage } from "./domain-types";

function failedOptimistic(): ChatMessage {
  return {
    msg_id: "local-1",
    client_msg_id: "c-1",
    conv_id: "d-a~b",
    sender: { user_id: "me", name: "me" },
    direction: "out",
    body: { kind: "text", text: "hi" },
    state: "FAILED",
    created_at_ms: "1",
    error: new ServiceError({
      code: "INTERNAL",
      message: "network down",
      actionId: "message.send",
      requestId: "req-1",
    }),
  };
}

describe("mergeMessages 服务端回显 SENT 清除旧 error", () => {
  it("合并为 SENT 时清除本地乐观行遗留 error", () => {
    const existing = [failedOptimistic()];
    const echo = normalizeMessage({
      msg_id: "srv-1",
      client_msg_id: "c-1",
      conv_id: "d-a~b",
      sender: { user_id: "me", name: "me" },
      direction: "out",
      body: { kind: "text", text: "hi" },
      created_at_ms: "2",
    });
    expect(echo.state).toBe("SENT");

    const merged = mergeMessages(existing, [echo]);
    expect(merged).toHaveLength(1);
    expect(merged[0].msg_id).toBe("srv-1");
    expect(merged[0].client_msg_id).toBe("c-1");
    expect(merged[0].state).toBe("SENT");
    // 旧的发送失败错误必须随 SENT 回显清除，否则已送达消息仍显示失败/重试。
    expect(merged[0].error).toBeNull();
  });

  it("非 SENT 合并保留既有 error（不误清失败态）", () => {
    const existing = [failedOptimistic()];
    const failedIncoming: ChatMessage = {
      ...failedOptimistic(),
      msg_id: "local-1",
      state: "FAILED",
    };
    const merged = mergeMessages(existing, [failedIncoming]);
    expect(merged[0].state).toBe("FAILED");
    expect(merged[0].error).not.toBeNull();
  });
});
