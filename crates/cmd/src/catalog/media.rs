//! 媒体域的命令声明（#329 起按域拆分；装配顺序在 `super` 的 CATALOG）。
//!
//! 本文件只有数据：每条命令一个 `spec(...)` 调用，模板在
//! `super` 里只存在一份。逐条的标注理由写在各自上方的注释里，
//! 与拆分前 `catalog.rs` 中的原文一致。

use super::{
    spec, Capability, CommandSpec, Confirmation, Idempotency, Param, ParamType, ScopeClass,
    SpecInput,
};

pub(super) const MEDIA_FILES_LIST: CommandSpec = spec(&SpecInput {
    id: "media.files.list",
    summary: "文件中心：按分类/文件夹翻页列出我能看到的文件与附件",
    params: "{category?: string, folder?: string, sort?: string, cursor?: string, limit?: number}",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::opt(
            "category",
            ParamType::Str,
            "分类（如 file/image/video/voice，服务端定义）",
        ),
        Param::opt("folder", ParamType::Str, "文件夹（服务端定义）"),
        Param::opt("sort", ParamType::Str, "排序：recent（默认）/ name / size"),
        Param::opt("cursor", ParamType::Str, "上一页给的续页游标"),
        Param::opt(
            "limit",
            ParamType::NonNegativeInt,
            "本页条数（服务端有上限）",
        ),
    ],
});

pub(super) const MEDIA_UPLOAD_GET: CommandSpec = spec(&SpecInput {
    id: "media.upload.get",
    summary: "查一个上传会话的状态（进度、是否秒传完成、过期时间）",
    params: "{upload_id: string}",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "upload_id",
        ParamType::Str,
        "上传会话 id（up_ 前缀）",
    )],
});

pub(super) const MEDIA_UPLOAD_START: CommandSpec = spec(&SpecInput {
    id: "media.upload.start",
    summary: "开一个上传会话（声明 digest 命中已有对象时秒传完成）",
    params: "{purpose: string, name: string, size: number, mime: string, digest?: string, duration_ms?: number, waveform?: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
    Param::req(
    "purpose",
    ParamType::Str,
    "用途：attachment / avatar / sticker / voice / video / file / backup / derived（服务端校验）",
    ),
    Param::req("name", ParamType::Str, "文件名"),
    Param::req("size", ParamType::NonNegativeInt, "声明大小（字节）"),
    Param::req("mime", ParamType::Str, "MIME 类型"),
    Param::opt("digest", ParamType::Str, "内容 SHA-256（hex）：填了才有秒传快路径，服务端会核对"),
    Param::opt(
        "duration_ms",
        ParamType::NonNegativeInt,
        "语音/视频时长（毫秒，可选）：purpose=voice/video 时随 UploadStart 一并提交",
    ),
    Param::opt(
        "waveform",
        ParamType::Str,
        "语音波形采样（服务端只存摘要，用于气泡占位宽度；可选）",
    ),
    ],
});

/// `media.upload.part` 的目录规格（**只定义，不执行**：`crates/cmd` 不依赖 client）。
///
/// 真实执行链（执行器在 `crates/client/src/execute/handlers.rs`，CLI 经
/// `wxlike_client::Executor::run` 泛化分发）：
/// 1. 执行器把 `data_base64` 解码或从 `file` 读原始字节；
/// 2. 调 `Http::upload_chunk(upload_id, offset, &bytes, sha256)`
///    （`crates/client/src/lib.rs`）→ `PUT /api/v1/uploads/{upload_id}/chunks?offset={offset}`，
///    body 为原始字节，`sha256` 非空时带 `x-chunk-sha256` 头；
/// 3. 服务端按 offset 顺序落盘，重复 offset 且摘要一致时幂等重放，返回
///    `UploadProgress{upload_id,offset,declared_size,complete}`。
///
/// 错误分类（`Http::upload_chunk` 经 `upload_status_error` 保留状态码后缀，
/// ffi `classify` 与 CLI 均据此区分）：401 未登录/token 过期、403 无权限、
/// 404 会话不存在或已过期、409 offset 错位/同 offset 字节冲突、413 分片超 `chunk_size`、
/// 400 分片摘要不符。**执行器不得在失败时返回假分片回执。**
///
/// 字节来源约定：JSON/CLI 传参用 `data_base64`（桌面 Tauri 桥同形，见
/// `ui/src-tauri/src/core_bridge/media.inc` 的 `data_base64`），或 `file` 给本地路径由
/// 执行器读取；二者二选一。CLI 另有专属 flag `--file <path>`（`--file -` 读 stdin），
/// 解析后并入 `file` 参数，优先级高于 `--param file=` / `--param data_base64=`。
/// `offset` 是字节偏移（服务端真实协议），不是 part_no。
pub(super) const MEDIA_UPLOAD_PART: CommandSpec = spec(&SpecInput {
    id: "media.upload.part",
    summary: "上传一个分片（v1 可续传：PUT /api/v1/uploads/{id}/chunks?offset=N，原始字节 body + 可选 x-chunk-sha256）",
    params: "{upload_id: string, offset: number, sha256?: string, data_base64?: string, file?: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req(
            "upload_id",
            ParamType::Str,
            "上传会话 id（up_ 前缀，来自 media.upload.start）",
        ),
        Param::req(
            "offset",
            ParamType::NonNegativeInt,
            "本片在整文件中的字节偏移；服务端按 offset 顺序写入，重复 offset 且摘要一致时幂等重放",
        ),
        Param::opt(
            "sha256",
            ParamType::Str,
            "本片 SHA-256 hex（可选）；非空时执行器带 x-chunk-sha256 头，服务端校验不符返回 400",
        ),
        Param::opt(
            "data_base64",
            ParamType::Str,
            "分片原始字节的 base64（JSON/CLI 传参惯例；与 file 二选一）",
        ),
        Param::opt(
            "file",
            ParamType::Str,
            "本地分片文件路径（CLI 可用 --file <path> 传入，--file - 表示从 stdin 读；执行器读取原始字节；与 data_base64 二选一）",
        ),
    ],
});

pub(super) const MEDIA_UPLOAD_COMPLETE: CommandSpec = spec(&SpecInput {
    id: "media.upload.complete",
    summary: "确认上传完成（分片传齐后落对象；未完成前对象不可引用）",
    params: "{upload_id: string, digest?: string, duration_ms?: number, waveform?: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("upload_id", ParamType::Str, "上传会话 id（up_ 前缀）"),
        Param::opt(
            "digest",
            ParamType::Str,
            "期望的内容 SHA-256（hex，可选，服务端核对）",
        ),
        Param::opt(
            "duration_ms",
            ParamType::NonNegativeInt,
            "语音/视频时长（毫秒，可选）：与 start 一致时随完成请求复核",
        ),
        Param::opt(
            "waveform",
            ParamType::Str,
            "语音波形采样（可选）：与 start 一致时随完成请求复核",
        ),
    ],
});

pub(super) const MEDIA_UPLOAD_CANCEL: CommandSpec = spec(&SpecInput {
    id: "media.upload.cancel",
    summary: "取消一个未完成的上传会话（释放其分片与配额）",
    params: "{upload_id: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "upload_id",
        ParamType::Str,
        "上传会话 id（up_ 前缀）",
    )],
});

pub(super) const MEDIA_OBJECT_ACCESS: CommandSpec = spec(&SpecInput {
    id: "media.object.access",
    summary: "为有权读的对象签发短期下载授权（带过期时间）",
    params: "{object_id: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "object_id",
        ParamType::Str,
        "对象 id（内容 digest）",
    )],
});

pub(super) const MEDIA_OBJECT_REVOKE: CommandSpec = spec(&SpecInput {
    id: "media.object.revoke",
    summary: "撤销一个对象已签发的全部下载授权（旧链接立即失效）",
    params: "{object_id: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "object_id",
        ParamType::Str,
        "对象 id（内容 digest）",
    )],
});
