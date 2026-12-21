import Foundation

// MARK: - CoreHandle.dispatch 的 action id 唯一事实源
//
// 每个 id 都必须能在 crates/cmd/data/entries/*.json 的 `command` 与
// contracts/actions/registry.yaml 的 cmd 面中找到（#685 起 cmd 面由
// tools/codegen/generate.py 生成 crates/cmd/src/catalog/generated.rs）。
// 静态核对：apps/mobile-ios/scripts/verify-actions.sh（verify_actions.py）。
//
// 重要：CoreHandle 的实际路由还受 crates/client-core/src/runtime/router.rs 约束。
// 下列 id 均为 router 已登记的读/写动作；未进 router 的动作（例如
// media.upload.part 二进制分片、identity.login.* / qr.login.* 登录、outbox.*）
// 一律**不得**经 CoreGateway.dispatch 发送——它们走 WxlikeClientGateway 的
// 类型化 FFI 方法（同一生成模块 wxlike_ffi），或在汇报中点名需要新增 FFI 导出。
//
// 写命令注意：client-core Session 对所有非 Read 能力都要求 ActionRequest 带
// idempotency_key（即使 catalog 标注 Idempotency::None，如 conv.ack /
// media.upload.start），因此 builder 对写动作统一生成 UUID 幂等键。

public enum CoreAction {
    // 读：身份 / 会话 / 历史 / 未读 / 媒体会话查询
    public static let meInfo: String = "me.info"
    public static let convList: String = "conv.list"
    public static let convHistory: String = "conv.history"
    public static let convUnread: String = "conv.unread"
    public static let mediaUploadGet: String = "media.upload.get"

    // 写：已读回执 / 文本消息 / 媒体上传会话建立与完成
    public static let convAck: String = "conv.ack"
    public static let msgSend: String = "msg.send"
    public static let mediaUploadStart: String = "media.upload.start"
    public static let mediaUploadComplete: String = "media.upload.complete"
}

/// 构造 CoreActionRequest 的 builder。参数名与 crates/cmd catalog 对齐，
/// 不臆造字段；catalog 未声明的参数不会被 client-core router 透传。
public enum CoreActionRequestBuilder {

    // MARK: 读

    /// me.info：无参，返回当前用户资料（router GET /api/me）。
    public static func meInfo() -> CoreActionRequest {
        CoreActionRequest(actionId: CoreAction.meInfo)
    }

    /// conv.list：无参复合动作，data 为会话数组（conv/kind/title/members/unread）。
    /// 服务端未提供分页游标；Swift 侧对返回数组做窗口化分页（见 ConversationsViewModel）。
    public static func convList() -> CoreActionRequest {
        CoreActionRequest(actionId: CoreAction.convList)
    }

    /// conv.history：{conv, before_seq, limit}；before_seq=0 表示从最新一页开始。
    /// 返回 data 形如 {messages:[...], next_before_seq:Int64}（见 WxlikeClient 映射）。
    public static func convHistory(conv: String, beforeSeq: Int64, limit: Int64) -> CoreActionRequest {
        CoreActionRequest(
            actionId: CoreAction.convHistory,
            params: [
                "conv": conv,
                "before_seq": beforeSeq,
                "limit": limit,
            ]
        )
    }

    /// conv.unread：{conv}，返回未读状态对象。
    public static func convUnread(conv: String) -> CoreActionRequest {
        CoreActionRequest(actionId: CoreAction.convUnread, params: ["conv": conv])
    }

    /// media.upload.get：{upload_id}，查询上传会话状态。
    public static func mediaUploadGet(uploadId: String) -> CoreActionRequest {
        CoreActionRequest(
            actionId: CoreAction.mediaUploadGet,
            params: ["upload_id": uploadId]
        )
    }

    // MARK: 写（统一带幂等键）

    /// conv.ack：{conv, seq?}；seq 缺省表示回执到最新。写动作，需幂等键。
    public static func convAck(conv: String, seq: Int64?) -> CoreActionRequest {
        var params: [String: Any] = ["conv": conv]
        if let seq = seq, seq > 0 {
            params["seq"] = seq
        }
        return CoreActionRequest(
            actionId: CoreAction.convAck,
            params: params,
            idempotencyKey: UUID().uuidString
        )
    }

    /// msg.send：catalog 参数 {conv, text, reply_to?}；router 仅保留
    /// text/quote_of/idempotency_key。**注意：当前 client-core router 不透传
    /// media_id**，因此图片消息不能经此动作发送；图片走 WxlikeClient.sendImage。
    public static func msgSendText(conv: String, text: String, idempotencyKey: String) -> CoreActionRequest {
        CoreActionRequest(
            actionId: CoreAction.msgSend,
            params: [
                "conv": conv,
                "text": text,
            ],
            idempotencyKey: idempotencyKey
        )
    }

    /// media.upload.start：{purpose, name, size, mime, digest}；写动作，需幂等键。
    /// 注意：它只建立上传会话；二进制分片 media.upload.part 未进 CoreHandle router，
    /// 分片字节走 WxlikeClient.mediaUploadPart。
    public static func mediaUploadStart(
        purpose: String,
        name: String,
        size: Int64,
        mime: String,
        digest: String
    ) -> CoreActionRequest {
        CoreActionRequest(
            actionId: CoreAction.mediaUploadStart,
            params: [
                "purpose": purpose,
                "name": name,
                "size": size,
                "mime": mime,
                "digest": digest,
            ],
            idempotencyKey: UUID().uuidString
        )
    }

    /// media.upload.complete：{upload_id, digest?}；写动作，需幂等键。
    public static func mediaUploadComplete(uploadId: String, digest: String?) -> CoreActionRequest {
        var params: [String: Any] = ["upload_id": uploadId]
        if let digest = digest, !digest.isEmpty {
            params["digest"] = digest
        }
        return CoreActionRequest(
            actionId: CoreAction.mediaUploadComplete,
            params: params,
            idempotencyKey: UUID().uuidString
        )
    }
}
