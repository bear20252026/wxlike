#!/usr/bin/env python3
"""#685 统一 Action 注册表完整性单测（零编译，仅 Python 标准库 + PyYAML）。

运行：
    python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v
    python3 scripts/tests/test_registry_unification.py

覆盖：
- registry.yaml 是唯一权威源：494 条、无重复 id；
- 分面计数冻结：cmd=55（原 wxlike_cmd::CATALOG）、bridge=443（原桌面 bridge）、
  重叠 4 条（media.upload.part/complete/cancel、video.stats），55 ∪ 443 - 4 = 494；
- cmd 面 55 条与 crates/cmd/tests/contract_v1_baseline.rs 的 BASELINE_IDS 顺序一致，
  且每条都有 cmd: 元数据块、order 为 0..54 连续；
- gen-contract.bridge_entries() 只产出 bridge 面（437），cmd-only 不进桌面 dispatch；
- 两个生成器 `--check` 零 diff，且 generated.rs 覆盖全部 55 个 cmd id。
"""

from __future__ import annotations

import importlib.util
import re
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REGISTRY = ROOT / "contracts" / "actions" / "registry.yaml"
GEN_CONTRACT = ROOT / "scripts" / "gen-contract.py"
CODEGEN = ROOT / "tools" / "codegen" / "generate.py"
GENERATED_RS = ROOT / "crates" / "cmd" / "src" / "catalog" / "generated.rs"
BASELINE_RS = ROOT / "crates" / "cmd" / "tests" / "contract_v1_baseline.rs"

# 合并前两套源的冻结规模（issue #685 验收：51 ∪ 437，交集 4）。
EXPECTED_TOTAL = 494
EXPECTED_CMD = 55
EXPECTED_BRIDGE = 443
EXPECTED_OVERLAP = {
    "media.upload.part",
    "media.upload.complete",
    "media.upload.cancel",
    "video.stats",
}


def _strip_rust_noise(text: str) -> str:
    """剥离 Rust 字符串/字符字面量与注释，只留代码骨架，供括号平衡检查。

    generated.rs 的 summary/params 字符串里含 ``{...}`` 等字符，直接数括号会误判，
    因此先按词法状态机跳过字符串与 ``//``、``/* */`` 注释。
    """
    out: list[str] = []
    i, n = 0, len(text)
    state = "code"
    while i < n:
        c = text[i]
        if state == "code":
            if c == "/" and i + 1 < n and text[i + 1] == "/":
                state = "line"
                i += 2
                continue
            if c == "/" and i + 1 < n and text[i + 1] == "*":
                state = "block"
                i += 2
                continue
            if c == '"':
                state = "str"
                out.append(" ")
                i += 1
                continue
            if c == "'":
                state = "char"
                out.append(" ")
                i += 1
                continue
            out.append(c)
            i += 1
            continue
        if state == "line":
            if c == "\n":
                state = "code"
                out.append("\n")
            i += 1
            continue
        if state == "block":
            if c == "*" and i + 1 < n and text[i + 1] == "/":
                state = "code"
                i += 2
                continue
            if c == "\n":
                out.append("\n")
            i += 1
            continue
        if state == "str":
            if c == "\\":
                i += 2
                continue
            if c == '"':
                state = "code"
                out.append(" ")
                i += 1
                continue
            if c == "\n":
                out.append("\n")
            i += 1
            continue
        # char 字面量
        if c == "\\":
            i += 2
            continue
        if c == "'":
            state = "code"
            out.append(" ")
            i += 1
            continue
        i += 1
    return "".join(out)


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


gen_contract = _load_module("gen_contract_685", GEN_CONTRACT)
codegen = _load_module("codegen_685", CODEGEN)


class RegistryUnificationTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = gen_contract.load_registry()
        cls.entries = gen_contract.registry_entries(cls.data)
        cls.ids = [e["id"] for e in cls.entries]
        cls.by_id = {e["id"]: e for e in cls.entries}
        cls.cmd_entries = codegen.load_cmd_actions()
        cls.cmd_ids = [e["id"] for e in cls.cmd_entries]
        cls.bridge_entries = gen_contract.bridge_entries(cls.entries)
        cls.bridge_ids = [e["id"] for e in cls.bridge_entries]

    def test_no_duplicate_ids_and_total_union(self):
        self.assertEqual(len(self.ids), EXPECTED_TOTAL)
        self.assertEqual(len(set(self.ids)), EXPECTED_TOTAL, "registry.yaml 存在重复 action id")
        # 51 ∪ 443 - 4 交集 = 490。
        self.assertEqual(
            EXPECTED_CMD + EXPECTED_BRIDGE - len(EXPECTED_OVERLAP), EXPECTED_TOTAL
        )

    def test_surface_partition_counts(self):
        cmd_set = set(self.cmd_ids)
        bridge_set = set(self.bridge_ids)
        self.assertEqual(len(cmd_set), EXPECTED_CMD)
        self.assertEqual(len(bridge_set), EXPECTED_BRIDGE)
        self.assertEqual(cmd_set & bridge_set, EXPECTED_OVERLAP)
        # 47 条 cmd-only（原 CATALOG 独有），446 条无 surfaces 的旧 bridge 条目。
        cmd_only = cmd_set - bridge_set
        self.assertEqual(len(cmd_only), EXPECTED_CMD - len(EXPECTED_OVERLAP))
        default_bridge = [e for e in self.entries if not e.get("surfaces")]
        self.assertEqual(len(default_bridge), EXPECTED_BRIDGE - len(EXPECTED_OVERLAP))
        # 显式双面条目恰好是 4 条重叠。
        dual = {
            e["id"]
            for e in self.entries
            if set(e.get("surfaces") or []) == {"bridge", "cmd"}
        }
        self.assertEqual(dual, EXPECTED_OVERLAP)

    def test_cmd_entries_have_metadata_and_contiguous_order(self):
        orders = [e["cmd"]["order"] for e in self.cmd_entries]
        self.assertEqual(sorted(orders), list(range(EXPECTED_CMD)))
        for entry in self.cmd_entries:
            cmd = entry["cmd"]
            for key in ("summary", "params_human", "capability", "scope",
                        "confirmation", "idempotency", "host", "const", "args"):
                self.assertIn(key, cmd, f"{entry['id']} 缺 cmd.{key}")
            self.assertIn("cmd", entry.get("surfaces", []))

    def test_cmd_ids_match_rust_baseline_order(self):
        """原 wxlike_cmd::CATALOG 的 55 条 id 与顺序必须原样保留。"""
        text = BASELINE_RS.read_text(encoding="utf-8")
        block = re.search(
            r"const BASELINE_IDS:\s*\[&str;\s*BASELINE_COMMANDS\]\s*=\s*\[(.*?)\];",
            text,
            re.S,
        )
        self.assertIsNotNone(block, "contract_v1_baseline.rs 缺 BASELINE_IDS")
        baseline_ids = re.findall(r'"([^"]+)"', block.group(1))
        self.assertEqual(len(baseline_ids), EXPECTED_CMD)
        self.assertEqual(self.cmd_ids, baseline_ids)

    def test_bridge_entries_exclude_cmd_only(self):
        """桌面 dispatch 产物只覆盖 bridge 面，cmd-only 不得混入（避免无路由臂说谎）。"""
        bridge_set = set(self.bridge_ids)
        for aid in self.cmd_ids:
            if aid not in EXPECTED_OVERLAP:
                self.assertNotIn(aid, bridge_set, f"cmd-only 动作 {aid} 混入 bridge 产物")
        # 4 条重叠必须同时在 bridge 面（桌面也 dispatch）。
        for aid in EXPECTED_OVERLAP:
            self.assertIn(aid, bridge_set)

    def test_generated_rust_catalog_covers_all_cmd_ids(self):
        self.assertTrue(GENERATED_RS.is_file(), "缺少生成文件 crates/cmd/src/catalog/generated.rs")
        text = GENERATED_RS.read_text(encoding="utf-8")
        for aid in self.cmd_ids:
            self.assertIn(f'id: "{aid}"', text, f"generated.rs 缺 cmd 动作 {aid}")
        # CATALOG 装配引用数 == 51 且无重复。
        block = re.search(
            r"pub const CATALOG:\s*&\[CommandSpec\]\s*=\s*&\[(.*?)\];", text, re.S
        )
        self.assertIsNotNone(block)
        refs = re.findall(r"\b([A-Z][A-Z0-9_]*)\b", block.group(1))
        self.assertEqual(len(refs), EXPECTED_CMD)
        self.assertEqual(len(refs), len(set(refs)))

    def test_generated_rust_delimiters_and_host_calls_closed(self):
        """generated.rs 必须括号平衡，且每个 with_host(spec(...)) 都正确闭合。

        回归：host 分支曾漏写 spec( 的右括号，生成 ``with_host(spec(&SpecInput {...},
        HostCapability::X);`` 导致整文件 unclosed delimiter，CI clippy 必红。
        """
        text = GENERATED_RS.read_text(encoding="utf-8")
        code = _strip_rust_noise(text)
        for open_ch, close_ch, label in (("(", ")", "paren"), ("[", "]", "bracket"),
                                         ("{", "}", "brace")):
            self.assertEqual(
                code.count(open_ch), code.count(close_ch),
                f"generated.rs {label} 括号不平衡：{code.count(open_ch)} vs {code.count(close_ch)}",
            )
        # 缺 spec 闭合括号的错误形状 ``}, HostCapability::`` 不得出现。
        self.assertNotRegex(
            text, r"\}\s*,\s*HostCapability::",
            "with_host(spec(...)) 疑似缺 spec( 右括号（应为 `}), HostCapability::`）",
        )
        host_cmds = [e for e in self.cmd_entries if e["cmd"].get("host", "none") != "none"]
        self.assertEqual(
            len(re.findall(r"\bwith_host\(", text)), len(host_cmds),
            "generated.rs 的 with_host 调用数与 registry cmd.host 非 none 条目数不一致",
        )
        for entry in host_cmds:
            cmd = entry["cmd"]
            variant = codegen._enum(codegen._RUST_HOST, cmd["host"])
            const = cmd["const"]
            open_pat = (
                r"const " + re.escape(const) + r":\s*CommandSpec\s*=\s*"
                r"with_host\(spec\(&SpecInput \{"
            )
            m = re.search(open_pat, text)
            self.assertIsNotNone(m, f"{const} 未以 with_host(spec(&SpecInput {{ 开头")
            semi = text.find(";", m.start())
            self.assertGreater(semi, m.start(), f"{const} 缺语句结束分号")
            block = text[m.start():semi + 1]
            expected_tail = f"}}), HostCapability::{variant});"
            self.assertTrue(
                block.rstrip().endswith(expected_tail),
                f"{const} 闭合错误，期望尾缀 {expected_tail!r}，实际尾部 {block[-80:]!r}",
            )

    def test_codegen_check_zero_diff(self):
        proc = subprocess.run(
            [sys.executable, str(CODEGEN), "--check"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
        )
        self.assertEqual(
            proc.returncode,
            0,
            f"tools/codegen/generate.py --check 失败：\n{proc.stdout}\n{proc.stderr}",
        )

    def test_gen_contract_check_zero_diff(self):
        proc = subprocess.run(
            [sys.executable, str(GEN_CONTRACT), "--check"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
        )
        self.assertEqual(
            proc.returncode,
            0,
            f"scripts/gen-contract.py --check 失败：\n{proc.stdout}\n{proc.stderr}",
        )


if __name__ == "__main__":
    unittest.main()
