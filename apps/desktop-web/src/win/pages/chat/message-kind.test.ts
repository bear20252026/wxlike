import { describe, expect, it } from "vitest";
import {
  buildSendBody,
  MessageKindValidationError,
  sendKindBlockedReason,
} from "./message-kind";

describe("chat 发送 kind 契约（对齐服务端 SendBody）", () => {
  it("text：默认 kind=text，trim 后保留正文与 quote_of", () => {
    const body = buildSendBody({ text: "  你好  ", quote_of: "q-1" });
    expect(body).toEqual({ kind: "text", text: "你好", quote_of: "q-1" });
  });

  it("image：body 逐字段带 kind=image 与 media_id，可选说明文字/duration_ms/quote_of", () => {
    const body = buildSendBody({
      kind: "image",
      media_id: "med-1",
      text: "看图",
      duration_ms: 0,
      quote_of: "q-2",
    });
    expect(body.kind).toBe("image");
    expect(body.media_id).toBe("med-1");
    expect(body.text).toBe("看图");
    expect(body.quote_of).toBe("q-2");
    expect(body.duration_ms).toBe(0);
  });

  it("image 缺 media_id：抛 MEDIA_ID_REQUIRED，且不降级成文本", () => {
    expect(() => buildSendBody({ kind: "image", text: "x" })).toThrowError(
      MessageKindValidationError,
    );
    try {
      buildSendBody({ kind: "image", text: "x" });
      throw new Error("应当抛错");
    } catch (e) {
      expect((e as MessageKindValidationError).code).toBe("MEDIA_ID_REQUIRED");
    }
  });

  it("text 空正文：抛 TEXT_REQUIRED（服务端 422）", () => {
    try {
      buildSendBody({ kind: "text", text: "   " });
      throw new Error("应当抛错");
    } catch (e) {
      expect(e).toBeInstanceOf(MessageKindValidationError);
      expect((e as MessageKindValidationError).code).toBe("TEXT_REQUIRED");
    }
  });

  it.each(["file", "voice", "video", "location", "card"])(
    "不支持的 kind=%s：本地明确拒绝并给 BLOCKED 原因，不发请求",
    (kind) => {
      try {
        buildSendBody({ kind, media_id: "m-1", duration_ms: 1200 });
        throw new Error("应当抛错");
      } catch (e) {
        expect(e).toBeInstanceOf(MessageKindValidationError);
        expect((e as MessageKindValidationError).code).toBe("UNSUPPORTED_MESSAGE_KIND");
        expect((e as Error).message).toContain(kind);
      }
    },
  );

  it("sendKindBlockedReason：text/image 可发返回 null，其余给禁用原因", () => {
    expect(sendKindBlockedReason("text")).toBeNull();
    expect(sendKindBlockedReason("image")).toBeNull();
    expect(sendKindBlockedReason("voice")).toMatch(/voice/);
    expect(sendKindBlockedReason("video")).toMatch(/video/);
    expect(sendKindBlockedReason("file")).toMatch(/file/);
    expect(sendKindBlockedReason("location")).toMatch(/location/);
    expect(sendKindBlockedReason("card")).toMatch(/card/);
    expect(sendKindBlockedReason("unknown-kind")).toMatch(/unknown-kind/);
  });

  it("未显式传 kind 时按 text 处理（与服务端默认一致）", () => {
    expect(buildSendBody({ text: "hi" }).kind).toBe("text");
  });
});
