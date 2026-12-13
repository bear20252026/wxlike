//! **#319 媒体命令面的"真面"用例**（文件中心、上传会话与对象权限）。
//!
//! 手法与 relations / group_admin 两份真面用例相同，但服务端面不在
//! platform，而在 `crates/features/media/src/http.rs`（wxlike-media，
//! 由 server 的 media_mount 挂载，鉴权与 platform 共用会话令牌）。
//! 本文件把那张 `/api/v1` 路由表抽出来逐条核对——开工前曾有人只看
//! `crates/platform/src/media.rs` 就断言"没有端点"，这组用例守的
//! 正是别再犯同样的错：**每条 media 命令都必须恰好命中一条
//! features/media 的真实路由**。
use wxlike_cmd::catalog::{
    self, Capability, Confirmation, Idempotency, ParamType, ScopeClass, CATALOG,
};
use wxlike_cmd::domains::{entries, EntryState};
fn workspace_root() -> &'static std::path::Path {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/cmd 的上两级必须是 workspace 根")
}
fn workspace_file(rel: &str) -> String {
    let path = workspace_root().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {}：{e}", path.display()))
}
/// 同一逻辑文件可能被目录化（如 `uploads.rs` → `uploads/mod.rs`），
/// 按候选顺序读第一个存在的；全部缺失时把候选与根目录一起报出来。
fn workspace_file_first(rels: &[&str]) -> String {
    let root = workspace_root();
    for rel in rels {
        let path = root.join(rel);
        if let Ok(src) = std::fs::read_to_string(&path) {
            return src;
        }
    }
    panic!(
        "以下候选路径都读不到：{rels:?}（workspace 根：{}）",
        root.display()
    );
}
/// #319 这批命令的 id，按 catalog 顺序。
const BATCH_IDS: [&str; 7] = [
    "media.files.list",
    "media.upload.get",
    "media.upload.start",
    "media.upload.complete",
    "media.upload.cancel",
    "media.object.access",
    "media.object.revoke",
];
// ---------------------------------------------------------------- 路由表

/// 抽 features/media `http.rs` 的 `router()` 路由表。
fn media_routes() -> Vec<(String, String)> {
    let src = workspace_file("crates/features/media/src/http.rs");
    let start = src
        .find("pub fn router(self) -> Router")
        .expect("media http 的 router() 搬了家或改了签名：同步更新本测试");
    let seg = &src[start..start + 6144];
    let body = &seg[..seg.find("\n    }").expect("router() 找不到函数尾")];
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(pos) = rest.find(".route(") {
        let after = &rest[pos + ".route(".len()..];
        let q1 = after.find('"').expect("route 后没有路径字面量");
        let after_q1 = &after[q1 + 1..];
        let q2 = after_q1.find('"').expect("路径字面量没有收尾引号");
        let path = after_q1[..q2].to_string();
        assert!(path.starts_with("/api"), "抽出来的不是 API 路径：{path}");
        let tail = &after_q1[q2..];
        let upto = tail.find(')').unwrap_or(tail.len()) + 1;
        let verb = ["post", "get", "put", "delete", "patch"]
            .iter()
            .find(|m| tail[..upto.min(tail.len())].contains(&format!("{m}(")))
            .unwrap_or_else(|| panic!("{path} 后面没有认得的动词"));
        out.push((verb.to_uppercase(), path));
        rest = &after[q1 + 1 + q2..];
    }
    assert!(
        out.len() >= 24,
        "只抽到 {} 条 media 路由，抽取器该更新了",
        out.len()
    );
    out
}

fn normalize_concrete(path: &str) -> String {
    let mut out = String::new();
    let mut chars = path.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '{' {
            for c in chars.by_ref() {
                if c == '}' {
                    break;
                }
            }
            out.push('*');
        } else {
            out.push(c);
        }
    }
    out
}

fn matching_routes(routes: &[(String, String)], method: &str, path: &str) -> Vec<String> {
    let want: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    routes
        .iter()
        .filter(|(m, _)| m == method)
        .filter(|(_, pattern)| {
            let got: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
            got.len() == want.len()
                && got
                    .iter()
                    .zip(&want)
                    .all(|(p, w)| p.starts_with('{') || p == w)
        })
        .map(|(_, p)| p.clone())
        .collect()
}

fn handler_segment<'a>(handlers_src: &'a str, id: &str) -> &'a str {
    let marker = format!("(\"{id}\",");
    let start = handlers_src
        .find(&marker)
        .unwrap_or_else(|| panic!("执行器分派表里找不到 {id} 的条目，抽取器该更新了"));
    let rest = &handlers_src[start + marker.len()..];
    let next_entry = rest.find("\n    (\"");
    let table_end = rest.find("\n];");
    let end = match (next_entry, table_end) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => panic!("{id} 的 handler 之后既没有条目也没有 `];`，表形状变了"),
    };
    &rest[..end]
}

fn handler_target(handlers: &str, id: &str) -> (String, String) {
    let seg = handler_segment(handlers, id);
    let mut lit = seg
        .split('"')
        .find(|s| s.starts_with("/api"))
        .unwrap_or_else(|| panic!("{id} 的 handler 里没有 /api 开头的路径字面量：{seg}"))
        .to_string();
    if let Some((head, _)) = lit.split_once('?') {
        lit = head.to_string();
    }
    let method = ["POST", "PUT", "DELETE", "PATCH"]
        .iter()
        .find(|m| seg.contains(&format!("\"{m}\"")))
        .map(|m| m.to_string())
        .unwrap_or_else(|| "GET".to_string());
    (method, lit)
}

/// **每条 #319 命令都恰好打在一条已存在的路由上**，且逐条钉死。
#[test]
fn batch_commands_point_at_their_own_endpoints() {
    let handlers = workspace_file("crates/client/src/execute/handlers.rs");
    let routes = media_routes();
    let want: [(&str, &str, &str); 7] = [
        ("media.files.list", "GET", "/api/v1/files"),
        ("media.upload.get", "GET", "/api/v1/uploads/*"),
        ("media.upload.start", "POST", "/api/v1/uploads"),
        (
            "media.upload.complete",
            "POST",
            "/api/v1/uploads/*/complete",
        ),
        ("media.upload.cancel", "POST", "/api/v1/uploads/*/cancel"),
        ("media.object.access", "POST", "/api/v1/objects/*/access"),
        ("media.object.revoke", "POST", "/api/v1/objects/*/revoke"),
    ];
    for (id, method, path) in want {
        let (got_method, got_path) = handler_target(&handlers, id);
        let got_path = normalize_concrete(&got_path);
        assert_eq!(
            (got_method.as_str(), got_path.as_str()),
            (method, path),
            "{id}"
        );
        let hits = matching_routes(&routes, method, &got_path);
        assert_eq!(hits.len(), 1, "{id} 命中 {hits:?}（应当恰好一条）");
    }
}

/// 匹配器要有牙 + 范围要有界：分片上传与下载是二进制数据面，
/// 命令面不许长出 `media.upload.chunk` / `media.object.download`；
/// 文件的改名/回收站/分享也不在本卡。
#[test]
fn matcher_has_teeth_and_scope_stays_put() {
    let routes = media_routes();
    assert!(matching_routes(&routes, "DELETE", "/api/v1/files").is_empty());
    assert!(matching_routes(&routes, "GET", "/api/v1/uploads").is_empty());
    assert_eq!(
        matching_routes(&routes, "PUT", "/api/v1/uploads/x/chunks").len(),
        1,
        "正例：分片端点确实存在（只是不进命令面）"
    );
    for id in [
        "media.upload.chunk",
        "media.object.download",
        "media.files.trash",
        "media.files.share",
        "media.object.get",
    ] {
        assert!(
            catalog::get(id).is_none(),
            "{id} 不在本卡范围，不许出现在 catalog 里"
        );
    }
}

// ---------------------------------------------------------------- 请求/查询形状

/// 从 `pub struct X { ... }` 源码片段抽出 `(字段名, 类型原文)`。
/// 只认字段声明行（`[pub] name: Type,`），跳过 `#[...]` 属性、注释与空行。
fn parse_struct_fields(src: &str, marker: &str) -> Vec<(String, String)> {
    let start = src
        .find(marker)
        .unwrap_or_else(|| panic!("找不到 {marker}"));
    let after = &src[start + marker.len()..];
    let body = &after[..after.find('}').expect("结构体找不到尾")];
    let mut out = Vec::new();
    for raw in body.lines() {
        let line = raw.trim().trim_end_matches(',');
        let line = line
            .strip_prefix("pub(crate) ")
            .or_else(|| line.strip_prefix("pub "))
            .unwrap_or(line);
        let Some((name, ty)) = line.split_once(':') else {
            continue; // 属性、注释、空行
        };
        let name = name.trim();
        let ty = ty.trim();
        if !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !ty.is_empty()
        {
            out.push((name.to_string(), ty.to_string()));
        }
    }
    out
}

/// 按「必备字段 + 类型子串」校验 DTO 契约。
/// 不钉死字段总数：允许后续 additive 字段演进，但必备字段缺失或类型漂移会红。
fn assert_struct_contract(src: &str, marker: &str, blob: &str) {
    let required: Vec<(&str, &str)> = blob
        .split_whitespace()
        .map(|tok| tok.split_once(':').expect("契约字段必须是 name:类型"))
        .collect();
    let fields = parse_struct_fields(src, marker);
    for (name, type_substr) in &required {
        let actual = fields
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("{marker} 缺少字段 {name}；实际字段：{fields:?}"));
        assert!(
            actual.1.contains(type_substr),
            "{marker} 字段 {name} 类型应含 `{type_substr}`，实际为 `{}`；全部字段：{fields:?}",
            actual.1
        );
    }
}

/// 校验源码片段包含给定 JSON 键（空格分隔字符串，避免长数组被 rustfmt 折行）。
fn assert_keys_present(src: &str, keys: &str, label: &str) {
    for key in keys.split_whitespace() {
        assert!(src.contains(&format!("\"{key}\"")), "{label} 缺键 {key}");
    }
}

/// 校验 CLI 帮助文本包含给定子命令（空格分隔字符串）。
fn assert_help_verbs(text: &str, verbs: &str) {
    for verb in verbs.split_whitespace() {
        assert!(
            text.contains(&format!("wxlike media {verb}")),
            "{verb} 不在帮助里：\n{text}"
        );
    }
}

/// 服务端 DTO 契约：`UploadStart`（核心 5 字段 + 可选语音 `duration_ms`/`waveform`）、
/// `CompleteBody`（digest + 可选语音元数据）、`FileListQuery`（5 个查询维度）。
/// 不硬编码字段个数，改为「必备字段 + 类型子串」校验；命令面实际发出的键另做存在性断言。
#[test]
fn dtos_are_pinned_to_the_server_shapes() {
    let http = workspace_file("crates/features/media/src/http.rs");
    // uploads 薄入口为 uploads.rs + uploads/core.rs；优先读实现文件，
    // 旧目录/扁平/预留子路径作为兜底，避免再次搬家即红。
    let uploads = workspace_file_first(&[
        "crates/features/media/src/uploads/core.rs",
        "crates/features/media/src/uploads/mod.rs",
        "crates/features/media/src/uploads.rs",
        "crates/features/media/src/uploads/start.rs",
    ]);
    let files = workspace_file("crates/features/media/src/files.rs");
    // 三个服务端 DTO 的必备字段 + 类型子串契约（不钉字段总数，允许 additive 演进）。
    // 字段以 `name:类型子串` 空格分隔写在单行 const 里，运行时解析，断言强度不变。
    const UPLOAD_START_FIELDS: &str = "purpose:Purpose name:String size:u64 mime:String digest:String duration_ms:Option<u32> waveform:Option<Vec<u8>>";
    const COMPLETE_BODY_FIELDS: &str =
        "digest:Option<String> duration_ms:Option<u32> waveform:Option<Vec<u8>>";
    const FILE_LIST_QUERY_FIELDS: &str = "category:Option<String> folder:Option<String> sort:Option<FileSort> cursor:Option<String> limit:Option<u32>";
    assert_struct_contract(&uploads, "pub struct UploadStart {", UPLOAD_START_FIELDS);
    assert_struct_contract(&http, "struct CompleteBody {", COMPLETE_BODY_FIELDS);
    assert_struct_contract(&files, "pub struct FileListQuery {", FILE_LIST_QUERY_FIELDS);
    // 语音波形语义：40 格、每格 0..=100（与消息层一致），防止契约被悄悄放宽。
    assert!(
        uploads.contains("WAVEFORM_BARS") && uploads.contains("*b > 100"),
        "UploadStart 语音波形校验（40 格 / 0..=100）丢失"
    );
    // 命令面发出的键必须覆盖 DTO：start 核心 5 键 + 语音两键（条件转发）。
    let handlers = workspace_file("crates/client/src/execute/handlers.rs");
    let seg = handler_segment(&handlers, "media.upload.start");
    const UPLOAD_START_KEYS: &str = "purpose name size mime digest duration_ms waveform";
    assert_keys_present(&seg, UPLOAD_START_KEYS, "upload.start");
    let seg = handler_segment(&handlers, "media.files.list");
    assert_keys_present(&seg, "category folder sort cursor limit", "files.list");
    assert!(
        !seg.contains("\"conv\""),
        "files.list 不许把 conv 当放行维度（#319）"
    );
}

// ---------------------------------------------------------------- 参数与标注

#[test]
fn batch_arguments_are_validated() {
    let start = catalog::get("media.upload.start").expect("在 catalog 里");
    let bad: [(serde_json::Value, catalog::ArgError); 2] = [
        (
            serde_json::json!({"purpose": "file"}),
            catalog::ArgError::Missing("name"),
        ),
        (
            serde_json::json!({"purpose": "file", "name": "a.pdf", "size": -1, "mime": "application/pdf"}),
            catalog::ArgError::WrongType {
                name: "size",
                expected: "integer",
            },
        ),
    ];
    for (body, want) in &bad {
        let err = catalog::validate_args(start, body).expect_err("应报错");
        assert_eq!(&err, want);
    }
    assert!(catalog::validate_args(
        start,
        &serde_json::json!({"purpose": "file", "name": "a.pdf", "size": 12, "mime": "application/pdf"})
    )
    .is_ok());
    let list = catalog::get("media.files.list").expect("在 catalog 里");
    assert!(
        catalog::validate_args(list, &serde_json::json!({})).is_ok(),
        "查询全可选"
    );
}

/// 标注口径：两条读 + 五条写；全部 `ScopeClass::Media`、
/// `needs_conv: false`（对象授权不走会话白名单）；确认一律 `None`
/// （revoke 可被重新 access 抵消，不是破坏性）；幂等不声明键
/// （服务端不读键头，天然去重靠 digest 主键与会话状态机）。
#[test]
fn batch_annotations_follow_the_rules() {
    for id in BATCH_IDS {
        let spec = catalog::get(id).expect("在 catalog 里");
        assert_eq!(spec.scope, ScopeClass::Media, "{id}");
        assert!(!spec.needs_conv, "{id} 不许走会话白名单");
        assert_eq!(spec.confirmation, Confirmation::None, "{id}");
        assert_eq!(spec.idempotency, Idempotency::None, "{id}");
        assert!(
            !spec.args.iter().any(|p| p.name == "idempotency_key"),
            "{id} 不许声明幂等键"
        );
        let want_cap = if id == "media.files.list" || id == "media.upload.get" {
            Capability::Read
        } else {
            Capability::Write
        };
        assert_eq!(spec.capability, want_cap, "{id}");
    }
    assert!(CATALOG.len() >= 49);
}

/// `params` 字符串与 `args` 双向一致。
#[test]
fn params_string_and_args_agree_both_ways() {
    for id in BATCH_IDS {
        let spec = catalog::get(id).expect("在 catalog 里");
        let declared: Vec<(&str, bool)> = spec.args.iter().map(|p| (p.name, p.required)).collect();
        assert_eq!(parse_params(spec.params), declared, "{id}");
    }
}

fn parse_params(raw: &str) -> Vec<(&str, bool)> {
    if raw == "无" {
        return Vec::new();
    }
    let inner = raw
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or_else(|| panic!("params 说明必须是 {{…}} 形状：{raw}"));
    inner
        .split(',')
        .map(|item| {
            let name = item.split(':').next().expect("参数名").trim();
            let optional = name.ends_with('?');
            (name.trim_end_matches('?'), !optional)
        })
        .collect()
}

// ---------------------------------------------------------------- 覆盖表

/// 覆盖表：media 域两条 blocked（#119 / #117）拆成 7 条 automated；
/// 迁移备份（#122）与拍照/录像（host_only）不在本卡，状态不许动。
#[test]
fn coverage_table_flips_and_keeps_the_rest() {
    let want: [(&str, &str); 7] = [
        ("文件中心查询", "media.files.list"),
        ("上传会话创建", "media.upload.start"),
        ("上传会话查询", "media.upload.get"),
        ("上传完成确认", "media.upload.complete"),
        ("上传会话取消", "media.upload.cancel"),
        ("对象访问授权", "media.object.access"),
        ("对象访问撤销", "media.object.revoke"),
    ];
    for (label, cmd) in want {
        let entry = entries()
            .iter()
            .find(|e| e.domain == "media" && e.label == label)
            .unwrap_or_else(|| panic!("覆盖表里没有 {label} 这条入口"));
        match &entry.state {
            EntryState::Command(id) => assert_eq!(id, cmd, "{label} 登记的命令不对"),
            other => panic!("{label} 本该是 automated（#319），现在是 {other:?}"),
        }
    }
    for old in ["文件中心与消息附件", "上传会话与对象权限"] {
        assert!(
            !entries()
                .iter()
                .any(|e| e.domain == "media" && e.label == old),
            "旧的合并条目 {old} 已被拆分，不应还留在覆盖表里"
        );
    }
    let backup = entries()
        .iter()
        .find(|e| e.domain == "media" && e.label == "聊天记录迁移与备份")
        .expect("迁移备份条目必须还在");
    assert!(
        matches!(backup.state, EntryState::Blocked { .. }),
        "迁移备份（#122）不在本卡，必须仍是 blocked"
    );
    assert!(
        entries().iter().any(|e| e.domain == "media"
            && e.label == "拍照/录像采集"
            && matches!(e.state, EntryState::Host(_))),
        "拍照/录像采集必须仍是 host_only"
    );
    // 域计数分开：media.* 与 video.* 不混（开发顺序清单的明文要求）。
    // #319 批次是 7 条；其后 media.upload.part 分片上传接入，media.* 共 8 条。
    let media_cmds = CATALOG
        .iter()
        .filter(|c| c.id.starts_with("media."))
        .count();
    assert_eq!(media_cmds, 8);
}

/// CLI / MCP 两面：media 域帮助与工具定义同步出现，且 scope 是 media。
#[test]
fn cli_and_mcp_surfaces_carry_the_batch() {
    let text = catalog::cli_help(Some("media"));
    const MEDIA_HELP_VERBS: &str = "files.list upload.get upload.start upload.complete upload.cancel object.access object.revoke";
    assert_help_verbs(&text, MEDIA_HELP_VERBS);
    for id in BATCH_IDS {
        let t = catalog::tool_definition(catalog::get(id).expect("在 catalog 里"));
        assert_eq!(t["_meta"]["wxlike/scope"], "media", "{id}");
        assert_eq!(t["_meta"]["wxlike/confirmation"], "none", "{id}");
    }
    let start = catalog::get("media.upload.start").expect("在 catalog 里");
    let size = start
        .args
        .iter()
        .find(|p| p.name == "size")
        .expect("声明了 size");
    assert_eq!(size.ty, ParamType::NonNegativeInt);
}
