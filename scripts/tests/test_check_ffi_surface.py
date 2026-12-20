#!/usr/bin/env python3
"""scripts/check-ffi-surface.py 的纯 Python 单测（零编译、零第三方依赖）。

运行：
    python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v

硬验收覆盖（issue #529 D2 + #639 升级）：
- 解析 #[uniffi::export] impl 块方法（含构造器/async）、自由函数、callback trait、Record；
- 未导出 impl 块、私有方法、pub(crate) 方法不得计入；
- #639 升级：方法参数类型/返回类型/错误类型（Result<T,E>）、Record 字段类型、
  #[derive(uniffi::Enum)] / #[derive(uniffi::Error)] 变体与字段导出；
- 词法修复回归：strip_comments 不得误截字符串内 //（http://）；match_brace 不得把
  字符字面量 '}' / 生命周期 'a 当字符串或括号；
- 模拟破坏：改方法名/签名/返回/错误类型、删 Record 条目、加 Record 字段、加 Enum 变体、
  改 Error 变体字段 → 守卫必须 exit=1 并列出精确双向差异。
"""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GUARD_PATH = ROOT / "scripts" / "check-ffi-surface.py"


def load_guard():
    spec = importlib.util.spec_from_file_location("check_ffi_surface", GUARD_PATH)
    module = importlib.util.module_from_spec(spec)
    sys.modules["check_ffi_surface"] = module
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


guard = load_guard()


def write_file(root: Path, rel: str, content: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


SYNTH_RS = '''\
//! synthetic FFI surface for unit tests.

#[derive(uniffi::Record, Clone, Debug)]
pub struct Rec {
    pub a: String,
    pub b: i32,
}

#[derive(uniffi::Enum, Clone, Copy)]
pub enum IgnoredEnum { A, B }

#[uniffi::export]
impl WxlikeClient {
    #[uniffi::constructor]
    pub fn new() -> Self { Self }

    pub fn foo(&self) -> String { String::new() }

    pub async fn bar(&self) -> Result<u32, String> { Ok(1) }

    fn private_hidden(&self) {}

    pub(crate) fn crate_only(&self) {}
}

impl WxlikeClient {
    pub fn non_exported_secret(&self) {}
}

#[uniffi::export]
pub fn baz_free(x: String) -> String { x }

#[uniffi::export(callback_interface)]
pub trait EventSink {
    fn on_event(&self, event_json: String);
}
'''

# 覆盖参数/返回/错误类型、Record 字段类型、Enum/Error 变体的富样例。
RICH_RS = '''\
//! rich synthetic FFI surface for #639 signature/type tests.
use std::sync::Arc;

#[derive(uniffi::Record, Clone, Debug)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(uniffi::Enum, Clone, Copy)]
pub enum Color {
    Red,
    Green,
    Blue,
}

#[derive(uniffi::Enum, Clone)]
pub enum FriendTarget {
    UserId(String),
    Handle(String),
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    #[error("not found: {code}")]
    NotFound { code: i32, detail: String },
    Network(String),
}

#[uniffi::export]
impl Svc {
    #[uniffi::constructor]
    pub fn new(name: String) -> Result<Arc<Self>, FfiError> { Ok(Arc::new(Self)) }

    pub fn translate(&self, text: String, lang: String) -> Result<Point, FfiError> {
        Ok(Point { x: 0.0, y: 0.0 })
    }

    pub fn ping(&self) -> String { "pong".to_string() }

    pub async fn fetch(&self, id: u64) -> Result<Vec<u8>, FfiError> { Ok(vec![]) }

    fn private_hidden(&self) {}

    pub(crate) fn crate_only(&self) {}
}

#[uniffi::export]
pub fn version() -> String { "1.0".to_string() }

#[uniffi::export(callback_interface)]
pub trait Sink {
    fn on_event(&self, event_json: String);
}
'''


class LexerRegressionTests(unittest.TestCase):
    def test_strip_comments_keeps_double_slash_inside_string(self):
        src = 'let u = "http://example.com/path"; // trailing comment'
        out = guard.strip_comments(src)
        self.assertIn("http://example.com/path", out)
        self.assertNotIn("trailing comment", out)
        # 字符串闭合引号保留。
        self.assertIn('"http://example.com/path"', out)

    def test_strip_comments_handles_block_comment_with_url(self):
        src = 'let x = 1; /* see http://x */ let y = 2;'
        out = guard.strip_comments(src)
        self.assertIn("let x = 1;", out)
        self.assertIn("let y = 2;", out)
        self.assertNotIn("http://x", out)

    def test_match_brace_ignores_char_literal_braces(self):
        src = "fn f() { let c = '}'; let d = '{'; }"
        open_idx = src.index("{")
        close = guard.match_brace(src, open_idx)
        self.assertEqual(src[close], "}")
        # 匹配到的是函数体最后一个 '}'，而不是字符字面量里的 '}'。
        self.assertEqual(close, len(src) - 1)

    def test_match_brace_ignores_lifetime(self):
        src = "fn f<'a>(x: &'a str) -> &'a str { x }"
        open_idx = src.index("{")
        close = guard.match_brace(src, open_idx)
        self.assertEqual(src[close], "}")
        self.assertEqual(close, len(src) - 1)

    def test_match_pair_parens_and_brackets(self):
        src = "Result<Vec<u8>, FfiError>"
        # 从第一个 '<' 做配对（match_pair 支持 '<'）。
        self.assertEqual(guard.match_pair(src, src.index("<")), src.rindex(">"))


class ParseTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        write_file(self.root, "crates/ffi/src/client/x.rs", SYNTH_RS)

    def tearDown(self):
        self._td.cleanup()

    def test_parses_methods_functions_records_and_excludes_private(self):
        surface = guard.parse_ffi_surface(self.root)
        self.assertEqual(surface.errors, [])
        ids = set(surface.methods)
        for expected in [
            "WxlikeClient.new",
            "WxlikeClient.foo",
            "WxlikeClient.bar",
            "baz_free",
            "EventSink.on_event",
        ]:
            self.assertIn(expected, ids, f"missing {expected}")
        # 私有方法、pub(crate) 与未导出 impl 块不得计入。
        self.assertNotIn("WxlikeClient.private_hidden", ids)
        self.assertNotIn("WxlikeClient.crate_only", ids)
        self.assertNotIn("WxlikeClient.non_exported_secret", ids)
        # Record 字段升级为 {name,type}。
        self.assertIn("Rec", surface.records)
        self.assertEqual(
            surface.records["Rec"],
            [{"name": "a", "type": "String"}, {"name": "b", "type": "i32"}],
        )
        # 非 Record 的 Enum 进入 enums 段而非 records。
        self.assertNotIn("IgnoredEnum", surface.records)
        self.assertIn("IgnoredEnum", surface.enums)

    def test_method_signature_params_return_error_and_flags(self):
        surface = guard.parse_ffi_surface(self.root)
        bar = surface.methods["WxlikeClient.bar"]
        self.assertTrue(bar["async"])
        self.assertEqual(bar["params"], [])  # &self 接收者不计入外绑参数
        self.assertEqual(bar["return_type"], "u32")
        self.assertEqual(bar["error_type"], "String")
        new = surface.methods["WxlikeClient.new"]
        self.assertTrue(new["constructor"])
        self.assertEqual(new["return_type"], "Self")
        self.assertIsNone(new["error_type"])
        foo = surface.methods["WxlikeClient.foo"]
        self.assertEqual(foo["return_type"], "String")
        self.assertIsNone(foo["error_type"])
        # callback trait 方法 kind 与参数。
        ev = surface.methods["EventSink.on_event"]
        self.assertEqual(ev["kind"], "callback-method")
        self.assertEqual(ev["params"], [{"name": "event_json", "type": "String"}])

    def test_update_then_check_green(self):
        rc = guard.main(["--root", str(self.root), "--update"])
        self.assertEqual(rc, 0)
        snap_path = self.root / "contracts/mobile/ffi-surface.json"
        self.assertTrue(snap_path.exists())
        snap = json.loads(snap_path.read_text(encoding="utf-8"))
        self.assertEqual(snap["schema_version"], 2)
        self.assertIn("enums", snap)
        self.assertIn("errors", snap)
        self.assertIn("methods", snap)
        # 幂等：再次 --check 必须绿。
        rc = guard.main(["--root", str(self.root)])
        self.assertEqual(rc, 0)

    def test_missing_snapshot_fails_with_hint(self):
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            rc = guard.main(["--root", str(self.root)])
        self.assertEqual(rc, 1)
        self.assertIn("--update", stderr.getvalue())


class RichSignatureParseTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        write_file(self.root, "crates/ffi/src/client/rich.rs", RICH_RS)

    def tearDown(self):
        self._td.cleanup()

    def test_parses_typed_params_return_error(self):
        surface = guard.parse_ffi_surface(self.root)
        self.assertEqual(surface.errors, [])
        tr = surface.methods["Svc.translate"]
        self.assertEqual(
            tr["params"],
            [{"name": "text", "type": "String"}, {"name": "lang", "type": "String"}],
        )
        self.assertEqual(tr["return_type"], "Point")
        self.assertEqual(tr["error_type"], "FfiError")
        self.assertFalse(tr["async"])
        fetch = surface.methods["Svc.fetch"]
        self.assertTrue(fetch["async"])
        self.assertEqual(fetch["return_type"], "Vec<u8>")
        self.assertEqual(fetch["error_type"], "FfiError")
        ctor = surface.methods["Svc.new"]
        self.assertTrue(ctor["constructor"])
        self.assertEqual(ctor["return_type"], "Arc<Self>")
        self.assertEqual(ctor["error_type"], "FfiError")
        # 私有 / pub(crate) 排除。
        self.assertNotIn("Svc.private_hidden", surface.methods)
        self.assertNotIn("Svc.crate_only", surface.methods)

    def test_parses_record_field_types(self):
        surface = guard.parse_ffi_surface(self.root)
        self.assertEqual(
            surface.records["Point"],
            [{"name": "x", "type": "f64"}, {"name": "y", "type": "f64"}],
        )

    def test_parses_enum_variants_including_tuple(self):
        surface = guard.parse_ffi_surface(self.root)
        color = surface.enums["Color"]["variants"]
        self.assertEqual([v["name"] for v in color], ["Red", "Green", "Blue"])
        self.assertTrue(all(v["shape"] == "unit" for v in color))
        target = surface.enums["FriendTarget"]["variants"]
        by_name = {v["name"]: v for v in target}
        self.assertEqual(by_name["UserId"]["shape"], "tuple")
        self.assertEqual(by_name["UserId"]["fields"], [{"name": "0", "type": "String"}])

    def test_parses_error_enum_struct_and_tuple_variants(self):
        surface = guard.parse_ffi_surface(self.root)
        self.assertIn("FfiError", surface.error_types)
        err = surface.error_types["FfiError"]
        by_name = {v["name"]: v for v in err["variants"]}
        self.assertEqual(by_name["NotFound"]["shape"], "struct")
        self.assertEqual(
            by_name["NotFound"]["fields"],
            [{"name": "code", "type": "i32"}, {"name": "detail", "type": "String"}],
        )
        self.assertEqual(by_name["Network"]["shape"], "tuple")
        self.assertEqual(by_name["Network"]["fields"], [{"name": "0", "type": "String"}])

    def test_update_snapshot_contains_upgraded_sections(self):
        rc = guard.main(["--root", str(self.root), "--update"])
        self.assertEqual(rc, 0)
        snap = json.loads(
            (self.root / "contracts/mobile/ffi-surface.json").read_text(encoding="utf-8")
        )
        self.assertEqual(snap["schema_version"], 2)
        self.assertTrue(any(m["id"] == "Svc.translate" and m["error_type"] == "FfiError"
                            for m in snap["methods"]))
        self.assertTrue(any(e["name"] == "FfiError" for e in snap["errors"]))
        self.assertTrue(any(e["name"] == "Color" for e in snap["enums"]))
        self.assertTrue(any(r["name"] == "Point" and r["fields"][0]["type"] == "f64"
                            for r in snap["records"]))


class BreakSimulationTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        write_file(self.root, "crates/ffi/src/client/x.rs", SYNTH_RS)
        self.assertEqual(guard.main(["--root", str(self.root), "--update"]), 0)

    def tearDown(self):
        self._td.cleanup()

    def _check(self) -> tuple[int, str]:
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            rc = guard.main(["--root", str(self.root)])
        return rc, stderr.getvalue()

    def test_rename_method_code_only_and_doc_only_red(self):
        """破坏：代码把 foo 改名为 foo2，契约未更新 → 双向差异都必须报红。"""
        rs = self.root / "crates/ffi/src/client/x.rs"
        rs.write_text(rs.read_text(encoding="utf-8").replace("fn foo(", "fn foo2("), encoding="utf-8")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("WxlikeClient.foo2", err)   # 代码新增、契约缺失
        self.assertIn("WxlikeClient.foo", err)    # 契约声称、代码已删

    def test_delete_record_entry_in_contract_red(self):
        """破坏：从 ffi-surface.json 删掉 Rec 条目 → 代码新增 Record 报红。"""
        snap_path = self.root / "contracts/mobile/ffi-surface.json"
        snap = json.loads(snap_path.read_text(encoding="utf-8"))
        snap["records"] = [r for r in snap["records"] if r["name"] != "Rec"]
        snap_path.write_text(json.dumps(snap), encoding="utf-8")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("Rec", err)
        self.assertIn("代码新增 Record", err)

    def test_remove_code_method_doc_only_red(self):
        """破坏：代码删除 bar 方法，契约仍登记 → 契约声称存在但代码没有，报红。"""
        rs = self.root / "crates/ffi/src/client/x.rs"
        text = rs.read_text(encoding="utf-8")
        text = text.replace("    pub async fn bar(&self) -> Result<u32, String> { Ok(1) }\n", "")
        rs.write_text(text, encoding="utf-8")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("WxlikeClient.bar", err)
        self.assertIn("已不存在", err)

    def test_add_record_field_red(self):
        """破坏：Record 新增字段而契约未更新 → 字段级漂移报红。"""
        rs = self.root / "crates/ffi/src/client/x.rs"
        text = rs.read_text(encoding="utf-8").replace(
            "    pub b: i32,\n", "    pub b: i32,\n    pub c: String,\n"
        )
        rs.write_text(text, encoding="utf-8")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("Rec", err)
        self.assertIn("新增字段", err)


class SignatureDriftTests(unittest.TestCase):
    """#639：参数/返回/错误类型、Enum/Error 变体、Record 字段类型漂移必须报红。"""

    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        write_file(self.root, "crates/ffi/src/client/rich.rs", RICH_RS)
        self.assertEqual(guard.main(["--root", str(self.root), "--update"]), 0)

    def tearDown(self):
        self._td.cleanup()

    def _check(self) -> tuple[int, str]:
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            rc = guard.main(["--root", str(self.root)])
        return rc, stderr.getvalue()

    def _mutate(self, old: str, new: str) -> None:
        rs = self.root / "crates/ffi/src/client/rich.rs"
        text = rs.read_text(encoding="utf-8")
        self.assertIn(old, text)
        rs.write_text(text.replace(old, new, 1), encoding="utf-8")

    def test_param_type_drift_red(self):
        self._mutate("text: String, lang: String", "text: i64, lang: String")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("Svc.translate", err)
        self.assertIn("参数签名漂移", err)

    def test_return_type_drift_red(self):
        self._mutate("-> Result<Point, FfiError>", "-> Result<PointV2, FfiError>")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("返回类型漂移", err)
        self.assertIn("PointV2", err)

    def test_error_type_drift_red(self):
        self._mutate("-> Result<Point, FfiError>", "-> Result<Point, OtherError>")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("错误类型漂移", err)
        self.assertIn("OtherError", err)

    def test_record_field_type_drift_red(self):
        self._mutate("pub x: f64,", "pub x: i64,")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("Point", err)
        self.assertIn("字段 x 类型漂移", err)

    def test_enum_added_variant_red(self):
        self._mutate("    Blue,\n}", "    Blue,\n    Yellow,\n}")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("Color", err)
        self.assertIn("新增变体", err)
        self.assertIn("Yellow", err)

    def test_error_variant_field_drift_red(self):
        self._mutate("NotFound { code: i32, detail: String }",
                     "NotFound { code: String, detail: String }")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("FfiError", err)
        self.assertIn("变体字段漂移", err)
        self.assertIn("code", err)

    def test_clean_snapshot_is_green(self):
        rc, err = self._check()
        self.assertEqual(rc, 0, msg=err)


class SplitTopLevelLexerTests(unittest.TestCase):
    """#656：split_top_level 不得被移位运算符 / char 字面量 / 箭头搞坏。"""

    def test_shift_operator_does_not_swallow_later_comma(self):
        self.assertEqual(guard.split_top_level("a, 1 << 2, b"), ["a", "1 << 2", "b"])
        self.assertEqual(guard.split_top_level("1 << 2 >> 1, x"), ["1 << 2 >> 1", "x"])

    def test_char_literal_comma_and_braces_ignored(self):
        self.assertEqual(guard.split_top_level("a, ',', b"), ["a", "','", "b"])
        self.assertEqual(guard.split_top_level("'}' , x"), ["'}'", "x"])
        self.assertEqual(guard.split_top_level("'\\n', y"), ["'\\n'", "y"])

    def test_arrow_and_fat_arrow_not_generic_close(self):
        self.assertEqual(guard.split_top_level("a -> b, c"), ["a -> b", "c"])
        self.assertEqual(guard.split_top_level("x => y, z"), ["x => y", "z"])

    def test_generic_inner_commas_still_grouped(self):
        self.assertEqual(
            guard.split_top_level("Result<u32, E>, next"),
            ["Result<u32, E>", "next"],
        )

    def test_string_literal_comma_ignored(self):
        self.assertEqual(guard.split_top_level('"a,b", c'), ['"a,b"', "c"])

    def test_nested_generic_double_gt_closes_two_levels(self):
        # #670：`>>` 是两层泛型闭合，不能被当成单个移位 token 吞掉，否则内层逗号
        # 不会在深度 0 切分，Result 的 error_type 会丢失。
        self.assertEqual(
            guard.split_top_level("Vec<Vec<i32>>, E"),
            ["Vec<Vec<i32>>", "E"],
        )
        self.assertEqual(
            guard.split_top_level("Result<Vec<Vec<i32>>, E>, next"),
            ["Result<Vec<Vec<i32>>, E>", "next"],
        )
        ok, err = guard._parse_result_return("Result<Vec<Vec<i32>>, String>")
        self.assertEqual(ok, "Vec<Vec<i32>>")
        self.assertEqual(err, "String")

    def test_hrtb_lifetime_and_arrow_in_params(self):
        # 参数位置的 HRTB `for<'a> Fn(...) -> &'a str` 内部尖括号/箭头不得破坏切分。
        self.assertEqual(
            guard.split_top_level("x: for<'a> Fn(&'a u8) -> &'a str, y: i32"),
            ["x: for<'a> Fn(&'a u8) -> &'a str", "y: i32"],
        )


class FnHeaderReturnScanTests(unittest.TestCase):
    """#670：返回类型扫描必须兼容 HRTB 箭头与 depth-0 where 子句边界。"""

    def parse(self, src: str):
        match = guard.FN_RE.search(src)
        self.assertIsNotNone(match, src)
        return guard.parse_fn_header(src, match)

    def test_nested_generic_result_error_extracted(self):
        parsed = self.parse("pub fn f() -> Result<Vec<Vec<i32>>, String> { Ok(()) }")
        self.assertEqual(parsed["return_type"], "Vec<Vec<i32>>")
        self.assertEqual(parsed["error_type"], "String")

    def test_hrtb_return_type_not_empty(self):
        parsed = self.parse(
            "pub fn h() -> impl for<'a> Fn(&'a u8) -> &'a str { |x| x }"
        )
        self.assertTrue(parsed["return_type"], parsed)
        self.assertIn("for<'a>", parsed["return_type"])
        self.assertIn("Fn", parsed["return_type"])
        self.assertIsNone(parsed["error_type"])

    def test_where_clause_excluded_from_return_type(self):
        # where 子句被并入返回类型会让结尾 `Result<...>$` 正则失配、error_type=None。
        parsed = self.parse(
            "pub fn wh<T>(x: T) -> Result<T, String> where T: Clone { Ok(x) }"
        )
        self.assertEqual(parsed["return_type"], "T")
        self.assertEqual(parsed["error_type"], "String")
        # 非 Result 返回：where 之后的约束不得拼进返回类型字符串。
        plain = self.parse("pub fn w<T>() -> u32 where T: Clone { 1 }")
        self.assertEqual(plain["return_type"], "u32")

    def test_hrtb_param_parsed(self):
        parsed = self.parse(
            "pub fn a(x: for<'a> Fn(&'a u8) -> &'a str, y: i32) -> u32 { 1 }"
        )
        self.assertEqual(
            [(p["name"], p["type"]) for p in parsed["params"]],
            [("x", "for<'a> Fn(&'a u8) -> &'a str"), ("y", "i32")],
        )


class ImplOwnerParseTests(unittest.TestCase):
    """#656：``impl Trait for Type`` 的方法归属必须是实现类型 Type，而非 trait。"""

    def test_impl_header_trait_for_type(self):
        owner, brace = guard._impl_header("impl Foo for Bar {")
        self.assertEqual(owner, "Bar")
        self.assertEqual(brace, len("impl Foo for Bar "))

    def test_impl_header_inherent(self):
        self.assertEqual(guard._impl_header("impl WxlikeClient {")[0], "WxlikeClient")

    def test_impl_header_generic(self):
        self.assertEqual(guard._impl_header("impl<T> Foo for Bar<T> {")[0], "Bar")
        self.assertEqual(guard._impl_header("impl<T> Wx<T> {")[0], "Wx")

    def test_impl_header_qualified_path(self):
        self.assertEqual(guard._impl_header("impl Foo for crate::svc::Bar {")[0], "Bar")

    def test_parse_trait_impl_owner_is_implementing_type(self):
        rs = '''\
#[uniffi::export]
impl MyTrait for MyClient {
    pub fn do_it(&self) -> String { String::new() }
}

#[uniffi::export]
impl<T> GenericTrait for GenericClient<T> {
    pub fn generic_call(&self) -> u32 { 1 }
}

#[uniffi::export]
impl InherentClient {
    pub fn inherent(&self) -> String { String::new() }
}
'''
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(root, "crates/ffi/src/client/impl.rs", rs)
            surface = guard.parse_ffi_surface(root)
            self.assertEqual(surface.errors, [])
            ids = set(surface.methods)
            self.assertIn("MyClient.do_it", ids)
            self.assertIn("GenericClient.generic_call", ids)
            self.assertIn("InherentClient.inherent", ids)
            # 不得把 trait 名误当 owner。
            self.assertNotIn("MyTrait.do_it", ids)
            self.assertNotIn("GenericTrait.generic_call", ids)


class FlatErrorCompareTests(unittest.TestCase):
    """#656：Error.flat_error 此前从未比较，补齐双向漂移。"""

    def _surface(self, flat: bool) -> guard.Surface:
        s = guard.Surface()
        s.error_types["E"] = {
            "variants": [{"name": "A", "shape": "unit", "fields": []}],
            "flat_error": flat,
        }
        return s

    def _snapshot(self, flat: bool) -> dict:
        return {
            "schema_version": 2,
            "errors": [{
                "name": "E", "flat_error": flat,
                "variants": [{"name": "A", "shape": "unit", "fields": []}],
            }],
        }

    def test_flat_error_drift_red(self):
        errs = guard.compare(self._surface(True), self._snapshot(False))
        self.assertTrue(any("flat_error" in e and "E" in e for e in errs), errs)
        errs2 = guard.compare(self._surface(False), self._snapshot(True))
        self.assertTrue(any("flat_error" in e and "E" in e for e in errs2), errs2)

    def test_flat_error_match_green(self):
        self.assertEqual(guard.compare(self._surface(True), self._snapshot(True)), [])
        self.assertEqual(guard.compare(self._surface(False), self._snapshot(False)), [])


class SchemaVersionTests(unittest.TestCase):
    """#656：契约 schema_version 缺失/过旧必须报错并提示 --update。"""

    def test_version_mismatch_red(self):
        errs = guard.compare(guard.Surface(), {"schema_version": 1})
        self.assertTrue(any("schema_version" in e for e in errs), errs)

    def test_version_missing_red(self):
        errs = guard.compare(guard.Surface(), {})
        self.assertTrue(any("schema_version" in e for e in errs), errs)

    def test_current_version_green(self):
        self.assertEqual(guard.compare(guard.Surface(), {"schema_version": 2}), [])


class FlatErrorEndToEndTests(unittest.TestCase):
    """端到端：flat_error 标记在代码与契约间漂移时守卫 exit=1。"""

    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        write_file(self.root, "crates/ffi/src/client/flat.rs", FLAT_ERROR_RS)
        self.assertEqual(guard.main(["--root", str(self.root), "--update"]), 0)

    def tearDown(self):
        self._td.cleanup()

    def _check(self) -> tuple[int, str]:
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            rc = guard.main(["--root", str(self.root)])
        return rc, stderr.getvalue()

    def test_flip_flat_error_in_contract_red(self):
        snap_path = self.root / "contracts/mobile/ffi-surface.json"
        snap = json.loads(snap_path.read_text(encoding="utf-8"))
        self.assertTrue(snap["errors"][0]["flat_error"])
        snap["errors"][0]["flat_error"] = False
        snap_path.write_text(json.dumps(snap), encoding="utf-8")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("flat_error", err)
        self.assertIn("FlatErr", err)

    def test_clean_green(self):
        rc, err = self._check()
        self.assertEqual(rc, 0, msg=err)


class RealRepoBaselineTests(unittest.TestCase):
    """#656：修复词法器/比较器后，真实仓库契约必须仍为 0 漂移（不得靠放宽过关）。"""

    def test_real_ffi_surface_check_green(self):
        rc = guard.main(["--root", str(ROOT)])
        self.assertEqual(rc, 0)


FLAT_ERROR_RS = '''\
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum FlatErr {
    #[error("boom")]
    Boom,
}

#[uniffi::export]
impl FlatClient {
    pub fn do_thing(&self) -> Result<u32, FlatErr> { Ok(1) }
}
'''


if __name__ == "__main__":
    unittest.main(verbosity=2)
