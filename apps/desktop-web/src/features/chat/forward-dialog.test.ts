import { describe, expect, it } from "vitest";
import { forwardRequest } from "./forward-dialog";

describe("M-50 转发请求携带源会话", () => {
  it("body 同时带源会话和目标会话，并对目标去重", () => {
    expect(forwardRequest("conv-source", ["msg-1", "msg-2"], ["conv-b", "conv-b", "conv-c"])).toEqual({
      from_conv_id: "conv-source",
      msg_ids: ["msg-1", "msg-2"],
      target_conv_ids: ["conv-b", "conv-c"],
    });
  });

  it("没有源会话时保留空值，由调用方拒绝提交", () => {
    expect(forwardRequest("", ["msg-1"], ["conv-b"]).from_conv_id).toBe("");
  });
});
