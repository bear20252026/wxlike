//! `tools/list` 的逐字节基线（#320 的替换门）。
//!
//! 口径：元工具 4 个（list / execute / inspect / jobs）+ catalog 55 条 = **59 个**。
//!
//! 翻新流程（别走自证循环）：基线里的旧项一律保留，新增项按契约手工插入，
//! **不得**用被测 rmcp 的输出整体覆盖预期；改完更新下面的 SHA-256 并在提交里写理由。
//! #320 那次是拿 `origin/main` 上手写分派编出的二进制 `--print-tools` 与 rmcp 版逐字节比对；
//! #316 这次是保留原 30 项字段与相对顺序、按六条好友契约插入 6 项，再用诊断与协议两条通道比对。

use serde_json::Value;
use wxlike_mcp::server::Server;

use wxlike_client::execute::Executor;
use wxlike_client::Http;
use wxlike_cmd::policy::Policy;
use wxlike_cmd::CATALOG;

const BASELINE: &str = include_str!("snapshots/tools_list.json");
/// `snapshots/tools_list.json` 的 SHA-256：动基线必须留下说明。
/// #331 翻新：`msg-send` 工具按契约加回可选参数 `reply_to`（#315 撤销、
/// 服务端透传由 #334 补齐后回接），其余 35 项逐字保留。
/// #317 翻新：按契约插入 relations 第二批 7 个工具（friend-remark-set /
/// friend-remove / friend-block-list / friend-block-add /
/// friend-block-remove / friend-privacy-get / friend-privacy-set，
/// 位置在 friend-request-decline 之后、与 catalog 顺序一致），
/// 原 36 项逐字保留。
/// #318 翻新：按契约插入群管理 3 个工具（group-announcement-get 在
/// group-info 之后；group-announcement-set / group-mute_all-set 在
/// group-add_member 之后），原 43 项逐字保留。
/// #319 翻新：按契约插入媒体 7 个工具（media-files-list /
/// media-upload-get 在 video-job-get 之后；media-upload-start /
/// media-upload-complete / media-upload-cancel / media-object-access /
/// media-object-revoke 在 video-view-report 之后），原 46 项逐字保留。
/// #318 缺口收口翻新：按契约插入 group-mute_all-get（在
/// group-announcement-get 之后、与 catalog 顺序一致），原 53 项
/// 逐字保留。
/// 媒体分片上传契约收口翻新：按 catalog 顺序在 media-upload-start 之后、
/// media-upload-complete 之前插入 media-upload-part（media.upload.part 的
/// MCP 工具，参数 upload_id/offset/sha256?/data_base64?/file?），原 54 项
/// 逐字保留；工具总数 54→55（51 条命令 + 4 个元工具）。
/// 2026-12-13 契约参数补齐翻新（仅参数面，工具总数仍 55）：msg.send 补
/// kind/media_id/duration_ms/waveform/quote_of（命令面 reply_to 由客户端
/// 翻译为服务端 quote_of，见 crates/client/src/execute/handlers/send_body/quote.rs）；
/// friend.request.create 的 to_user_id 改可选并补 to_handle/to_phone（服务端
/// crates/platform/src/domain/friends/core.rs resolve_friend_target 有「恰好一个」守卫）；
/// media.upload.start/complete 各补 duration_ms/waveform（服务端
/// crates/features/media/src/uploads/core.rs validate_voice_upload_meta 读取校验）。
/// 基线由 `wxlike-mcp --print-tools` 官方诊断入口重新生成，diff 仅含上述 4 条命令。
/// B2 翻新：按 catalog 顺序在 msg-recall 之后插入 msg-secret-send / msg-typing /
/// msg-receipt-read / msg-forward-merge 4 个工具；工具总数 55→59（55 条命令 + 4 个元工具）。
const BASELINE_SHA256: &str = "f10da03c537787539de2fb38cad5bda1ec662bcc34faaefdde1611cea13d20a8";

fn server() -> Server {
    let policy = Policy::none();
    Server::new(
        Executor::new(Http::new("http://127.0.0.1:1"), policy.clone()),
        policy,
    )
}

fn frame(srv: &mut Server, id: i64, method: &str) -> Value {
    let line = srv
        .handle_line(&format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}"}}"#
        ))
        .expect("response");
    serde_json::from_str(&line).expect("json")
}

/// 基线文件自己要先可信：它必须还是当初那份，不是后来被顺手改过的。
#[test]
fn baseline_is_54_tools_and_matches_its_own_hash() {
    use sha2::{Digest as _, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(BASELINE.as_bytes());
    assert_eq!(
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        BASELINE_SHA256,
        "快照文件被动过"
    );
    let base: Value = serde_json::from_str(BASELINE).expect("baseline json");
    assert_eq!(base["tools"].as_array().expect("tools").len(), 59);
}

/// 诊断通道：逐字节。
#[test]
fn tools_dump_is_byte_identical_to_the_baseline() {
    let dump = server().tools_dump();
    let want = BASELINE.trim_end_matches('\n');
    if dump != want {
        for (i, (a, b)) in dump.lines().zip(want.lines()).enumerate() {
            assert!(a == b, "第 {} 行起不一致：\n现在: {a}\n基线: {b}", i + 1);
        }
        panic!(
            "行数不同：现在 {} 行，基线 {} 行",
            dump.lines().count(),
            want.lines().count()
        );
    }
}

/// 协议通道：经 rmcp 序列化再解析回来，必须与基线是同一份 JSON。
#[test]
fn tools_list_frame_matches_the_baseline() {
    let mut srv = server();
    srv.handle_line(
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
    )
    .expect("initialize");
    let base: Value = serde_json::from_str(BASELINE).expect("baseline json");
    assert_eq!(
        frame(&mut srv, 1, "tools/list")["result"]["tools"],
        base["tools"],
        "tools/list 与基线不一致"
    );
}

/// 数量口径写死：55 条命令 + 4 个元工具，多的少的都算回归。
#[test]
fn tool_count_is_commands_plus_four_meta_tools() {
    let dump: Value = serde_json::from_str(&server().tools_dump()).expect("dump json");
    let tools = dump["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), CATALOG.len() + 4, "元工具口径是 4 个");
    for spec in CATALOG {
        assert!(
            tools
                .iter()
                .any(|t| t["name"] == spec.tool_name() && t["_meta"]["wxlike/actionId"] == spec.id),
            "缺工具 {}",
            spec.tool_name()
        );
    }
    for meta in ["im_list_commands", "im_execute", "im_inspect", "im_jobs"] {
        assert!(tools.iter().any(|t| t["name"] == meta), "缺元工具 {meta}");
    }
}
