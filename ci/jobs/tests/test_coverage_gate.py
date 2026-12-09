#!/usr/bin/env python3
"""C11 覆盖率门禁的两条"假失败"规则自测。

`cargo fmt` 会把七行的调用压成一行、给单行 match 臂补花括号，也会让
`pub mod` 声明在 diff 里看起来是"新增行"。这两种情况都不是本 PR 新增的
可执行代码，如果照旧要求"改动行覆盖率 ≥ 90%"，门禁就会永远红在纯格式化上。

这里钉死三件事：

1. `mod` / `pub mod` / `extern crate` 不算可插桩行（它们不产生覆盖率记录）；
2. 注释、属性、空行、`use`（含跨行 `use` 的续行）同样不算；
3. 真正的语句（调用、`return`、`match` 臂）仍然算——规则不能宽到把
   安全路径的真实改动也放过。
"""

from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "ci" / "jobs" / "build" / "check_coverage.py"


def load_module():
    spec = importlib.util.spec_from_file_location("check_coverage", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class InstrumentableLinesTest(unittest.TestCase):
    def setUp(self) -> None:
        self.check = load_module()

    def pick(self, rows: dict[int, str]) -> set[int]:
        return self.check.instrumentable_lines(rows)

    def test_module_declarations_are_not_instrumentable(self) -> None:
        rows = {
            1: "pub mod calls_mount;",
            2: "mod internal;",
            3: "pub(crate) mod shared;",
            4: "extern crate alloc;",
        }
        self.assertEqual(self.pick(rows), set())

    def test_comments_attributes_and_imports_are_not_instrumentable(self) -> None:
        rows = {
            1: "",
            2: "// 普通注释",
            3: "/// 文档注释",
            4: "#[allow(dead_code)]",
            5: "#![allow(clippy::too_many_arguments)]",
            6: "use crate::domain::users::User;",
            7: "pub use crate::domain::users::{",
            8: "    User,",
            9: "};",
        }
        self.assertEqual(self.pick(rows), set())

    def test_real_statements_stay_in_scope(self) -> None:
        rows = {
            10: '    self.create_session_for_device_audience(user_id, ttl_ms, "user")',
            11: "    _ => {",
            12: "        return Err(PlatformError::BadInput(",
            13: "            \"audience must be \\\"user\\\" or \\\"admin\\\"\",",
            14: "        ))",
            15: "    }",
        }
        self.assertEqual(self.pick(rows), set(rows))


if __name__ == "__main__":
    unittest.main()
