/**
 * 发送消息 kind 的 web 层契约校验（仅发送/媒体相关）。
 *
 * 事实来源（只读核对，不改服务器）：`server/src/history/model.rs::SendBody`
 * 与 `server/src/history/handlers.rs::send_message`：
 *  - 服务端发送链路已支持 `kind = "text" | "image" | "voice"`（voice 走
 *    `msg.voice` 自定义体，需 media_id + duration_ms(1..60000) + 40 格 waveform）；
 *  - `kind=image` 必须带非空 `media_id`，否则 400 `MEDIA_ID_REQUIRED`；
 *  - `kind=text` 必须有非空 `text`，否则 422 `text required`；
 *  - `quote_of` / `idempotency_key` 为合法字段。
 *
 * 桌面 web 端**刻意只开放 text/image 发送**：voice 在桌面端仅接收与播放
 * （见 voice-bubble.tsx），不做录音/上传；录音→发送由 Android 端实现。
 * 因此 web 层在调用 `messaging.send` 之前先做同一套校验：不支持的 kind
 * 明确拒绝并给出原因，绝不把 file/voice/video 伪装成文本、也不假装发送成功。
 * 若未来桌面端开放语音发送，再在 `SERVER_SUPPORTED_SEND_KINDS` 与本文件放开，
 * 并把 `duration_ms` / `waveform` 纳入归一化 body。
 */

/** 服务端 `SendBody.kind` 当前真正接受的枚举。 */
export const SERVER_SUPPORTED_SEND_KINDS = ["text", "image"] as const;
export type SupportedSendKind = (typeof SERVER_SUPPORTED_SEND_KINDS)[number];

/**
 * UI 可能出现、但服务端发送链路尚未实现的 kind → 缺失层说明（BLOCKED）。
 * 这些 kind 不是"前端 bug"，而是服务端 `SendBody` 枚举/落库/渲染尚未就绪。
 */
export const BLOCKED_SEND_KIND_REASON: Record<string, string> = {
  file: "文件消息（kind=file）暂不可发：服务端 msg.send 当前仅支持 text/image，文件消息落库与气泡渲染待服务端扩展",
  voice: "语音消息（kind=voice）桌面端仅支持接收与播放，不提供录音发送；录音→上传→发送请使用 Android 端",
  video: "视频消息（kind=video）暂不可发：服务端 SendBody 尚无 video 枚举与 duration_ms 落库，视频发送已禁用",
  location: "位置消息（kind=location）暂不可发：服务端尚无 location 枚举与经纬度字段，已禁用",
  card: "名片消息（kind=card）暂不可发：服务端尚无 card 枚举与 userId 字段，已禁用",
};

export interface SendBodyInput {
  kind?: string;
  text?: string;
  media_id?: string;
  /** 语音/视频时长（毫秒）；当前服务端未建模，仅在调用方显式提供时透传保留。 */
  duration_ms?: number;
  width?: number;
  height?: number;
  quote_of?: string;
  [key: string]: unknown;
}

/** 归一化后的发送 body：只保留服务端契约字段（外加调用方附加的展示元数据由调用方展开）。 */
export interface NormalizedSendBody {
  kind: SupportedSendKind;
  text?: string;
  media_id?: string;
  duration_ms?: number;
  quote_of?: string;
  /** 与 service 层 MessageBody 的索引签名对齐，允许透传 name/size/mime 等展示元数据。 */
  [key: string]: unknown;
}

export class MessageKindValidationError extends Error {
  readonly code: string;
  constructor(code: string, message: string) {
    super(message);
    this.name = "MessageKindValidationError";
    this.code = code;
  }
}

/** 归一化 kind；非法/未支持值直接抛带 BLOCKED 原因的错误。 */
export function normalizeSendKind(kind: string | undefined): SupportedSendKind {
  const k = (kind ?? "text").trim() || "text";
  if ((SERVER_SUPPORTED_SEND_KINDS as readonly string[]).includes(k)) {
    return k as SupportedSendKind;
  }
  const reason = BLOCKED_SEND_KIND_REASON[k];
  throw new MessageKindValidationError(
    "UNSUPPORTED_MESSAGE_KIND",
    reason ?? `不支持的消息类型 kind=${k}（服务端当前仅支持 text/image）`,
  );
}

/**
 * 构造并校验发送 body。
 * @throws {MessageKindValidationError} 空文本 / 图片缺 media_id / 不支持的 kind。
 */
export function buildSendBody(input: SendBodyInput): NormalizedSendBody {
  const kind = normalizeSendKind(input.kind);
  const text = (input.text ?? "").trim();
  const mediaId = (input.media_id ?? "").trim();

  if (kind === "text") {
    if (!text) {
      throw new MessageKindValidationError(
        "TEXT_REQUIRED",
        "文本消息不能为空（服务端对空 text 返回 422 text required）",
      );
    }
    const body: NormalizedSendBody = { kind, text };
    if (input.quote_of) body.quote_of = String(input.quote_of);
    return body;
  }

  // kind === "image"
  if (!mediaId) {
    throw new MessageKindValidationError(
      "MEDIA_ID_REQUIRED",
      "图片消息必须先完成分片上传并携带非空 media_id，不得静默降级为文本",
    );
  }
  const body: NormalizedSendBody = { kind, media_id: mediaId };
  if (text) body.text = text;
  if (
    typeof input.duration_ms === "number" &&
    Number.isFinite(input.duration_ms) &&
    input.duration_ms >= 0
  ) {
    body.duration_ms = Math.round(input.duration_ms);
  }
  if (input.quote_of) body.quote_of = String(input.quote_of);
  return body;
}

/** UI 用：某 kind 当前是否可发；不可发时返回面向用户的禁用原因。 */
export function sendKindBlockedReason(kind: string): string | null {
  if ((SERVER_SUPPORTED_SEND_KINDS as readonly string[]).includes(kind)) return null;
  return BLOCKED_SEND_KIND_REASON[kind] ?? `kind=${kind} 暂不支持（服务端当前仅支持 text/image）`;
}
