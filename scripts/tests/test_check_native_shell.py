#!/usr/bin/env python3
"""scripts/check-native-shell.py 的纯 Python 单测（零编译、零第三方依赖）。

运行：
    python3 -m unittest scripts.tests.test_check_native_shell -v
    python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v

硬验收覆盖（第二波 android 原生壳边界）：
- 干净的类生产树（Compose / 协程 / 已登记 JDK 薄适配器 / Keystore 加密落盘）必须 0 违规；
- 逐类注入越界（Room/OkHttp/JDBC/Jetpack Security/Bean Validation、适配器外的
  HttpURLConnection、壳内 SQL、明文 token 落盘）必须 exit=1 且输出 file:line + 类别；
- 测试源码默认不扫，--include-tests 才扫；
- 对真实仓库根跑一次，证明守卫对 origin/main 是绿的（main 0 违例）。
"""

from __future__ import annotations

import contextlib
import importlib.util
import io
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GUARD_PATH = ROOT / "scripts" / "check-native-shell.py"


def load_guard():
    spec = importlib.util.spec_from_file_location("check_native_shell", GUARD_PATH)
    module = importlib.util.module_from_spec(spec)
    sys.modules["check_native_shell"] = module
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


guard = load_guard()


def write_file(root: Path, rel: str, content: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


MAIN = "apps/mobile-android/app/src/main/java/com/wxlike/mobile"
TEST = "apps/mobile-android/app/src/test/java/com/wxlike/mobile"

# 一棵合法的最小生产树：Compose/协程/AndroidX 正常使用；JDK HTTP 仅在登记适配器目录；
# Keystore 加密后的密文经 SharedPreferences 落盘（键名不含敏感词、值为 encoded）。
CLEAN_FILES = {
    f"{MAIN}/ui/v2/pages/chat/ChatScreen.kt": (
        "package com.wxlike.mobile.ui.v2.pages.chat\n"
        "import androidx.compose.runtime.Composable\n"
        "import kotlinx.coroutines.flow.Flow\n"
        "@Composable fun ChatScreen() {}\n"
    ),
    f"{MAIN}/core/session/HttpSessionRefreshGateway.kt": (
        "package com.wxlike.mobile.core.session\n"
        "import java.net.HttpURLConnection\n"
        "import java.net.URL\n"
        "class HttpSessionRefreshGateway { fun post() {} }\n"
    ),
    f"{MAIN}/ui/v2/feature/call/AndroidHttpCallSignalingGateway.kt": (
        "package com.wxlike.mobile.ui.v2.feature.call\n"
        "import java.net.HttpURLConnection\n"
        "import java.net.URL\n"
        "class CallGateway { fun send() {} }\n"
    ),
    f"{MAIN}/core/session/AndroidKeyStoreSessionCrypto.kt": (
        "package com.wxlike.mobile.core.session\n"
        "import java.security.KeyStore\n"
        "import javax.crypto.Cipher\n"
        "class CipherStore {\n"
        "  fun persist(prefs: android.content.SharedPreferences, encoded: String) {\n"
        "    prefs.edit().putString(KEY_SESSION_BLOB, encoded).commit()\n"
        "  }\n"
        "}\n"
    ),
}


class CleanTreeTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        for rel, content in CLEAN_FILES.items():
            write_file(self.root, rel, content)

    def tearDown(self):
        self._td.cleanup()

    def test_clean_tree_has_zero_findings(self):
        findings, n = guard.check(self.root)
        self.assertEqual(findings, [], msg="\n".join(findings))
        self.assertEqual(n, len(CLEAN_FILES))

    def test_main_returns_zero(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(io.StringIO()):
            code = guard.main(["--root", str(self.root)])
        self.assertEqual(code, 0)
        self.assertIn("0 越界", buf.getvalue())


class ViolationFixtureTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def _inject(self, rel: str, content: str, expected_category: str):
        write_file(self.root, rel, content)
        findings, _ = guard.check(self.root)
        self.assertTrue(findings, f"期望 {expected_category} 被检出，但 0 违规")
        joined = "\n".join(findings)
        self.assertIn(expected_category, joined)
        # 必须带 file:line 定位
        self.assertRegex(joined, r"apps/mobile-android/.*\.kt:\d+:")
        return findings

    def test_room_import_is_forbidden(self):
        self._inject(
            f"{MAIN}/data/chat/BadDao.kt",
            "package com.wxlike.mobile.data.chat\nimport androidx.room.Dao\n@Dao interface BadDao\n",
            "FORBIDDEN_IMPORT",
        )

    def test_okhttp_import_is_forbidden(self):
        self._inject(
            f"{MAIN}/ui/v2/feature/favorites/BadClient.kt",
            "package com.wxlike.mobile.ui.v2.feature.favorites\nimport okhttp3.OkHttpClient\n",
            "FORBIDDEN_IMPORT",
        )

    def test_jdbc_import_is_forbidden(self):
        self._inject(
            f"{MAIN}/data/BadJdbc.kt",
            "package com.wxlike.mobile.data\nimport java.sql.Connection\n",
            "FORBIDDEN_IMPORT",
        )

    def test_jetpack_security_import_is_forbidden(self):
        self._inject(
            f"{MAIN}/core/session/BadPrefs.kt",
            "package com.wxlike.mobile.core.session\nimport androidx.security.crypto.EncryptedSharedPreferences\n",
            "FORBIDDEN_IMPORT",
        )

    def test_bean_validation_import_is_forbidden(self):
        self._inject(
            f"{MAIN}/ui/v2/domain/money/BadValidator.kt",
            "package com.wxlike.mobile.ui.v2.domain.money\nimport javax.validation.Valid\n",
            "FORBIDDEN_IMPORT",
        )

    def test_jdk_http_outside_adapter_is_flagged(self):
        # 适配器目录之外的页面直接用 HttpURLConnection → 越界
        self._inject(
            f"{MAIN}/ui/v2/pages/chat/ChatPage.kt",
            "package com.wxlike.mobile.ui.v2.pages.chat\nimport java.net.HttpURLConnection\nimport java.net.URL\n",
            "JDK_HTTP_OUTSIDE_ADAPTER",
        )

    def test_sql_in_source_is_flagged(self):
        self._inject(
            f"{MAIN}/data/chat/BadQuery.kt",
            "package com.wxlike.mobile.data.chat\n"
            "fun q() = \"SELECT id, body FROM messages WHERE id = 1\"\n",
            "SQL_IN_SOURCE",
        )

    def test_plaintext_token_persist_is_flagged(self):
        self._inject(
            f"{MAIN}/core/session/BadTokenStore.kt",
            "package com.wxlike.mobile.core.session\n"
            "fun save(prefs: android.content.SharedPreferences, token: String) {\n"
            "  prefs.edit().putString(\"token\", token).apply()\n"
            "}\n",
            "PLAINTEXT_SECRET_PERSIST",
        )

    def test_main_returns_one_on_violation(self):
        write_file(
            self.root,
            f"{MAIN}/data/Bad.kt",
            "package com.wxlike.mobile.data\nimport okhttp3.OkHttpClient\n",
        )
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(io.StringIO()):
            code = guard.main(["--root", str(self.root)])
        self.assertEqual(code, 1)
        self.assertIn("FORBIDDEN_IMPORT", buf.getvalue())


class TestSourceScopeTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        # 主源码目录存在但为空（守卫默认只扫 main）；违规只放在测试源码
        (self.root / MAIN).mkdir(parents=True, exist_ok=True)
        write_file(
            self.root,
            f"{TEST}/BadTest.kt",
            "package com.wxlike.mobile\nimport okhttp3.OkHttpClient\n",
        )

    def tearDown(self):
        self._td.cleanup()

    def test_test_sources_excluded_by_default(self):
        findings, n = guard.check(self.root)
        self.assertEqual(findings, [])
        self.assertEqual(n, 0)

    def test_include_tests_scans_test_sources(self):
        findings, n = guard.check(self.root, include_tests=True)
        self.assertEqual(n, 1)
        self.assertTrue(any("FORBIDDEN_IMPORT" in f for f in findings))


class RealRepoGreenTests(unittest.TestCase):
    """守卫对真实 origin/main 工作树必须 0 违例（main 绿基线）。"""

    def test_real_repo_has_zero_findings(self):
        findings, n = guard.check(ROOT)
        self.assertGreater(n, 100, "真实仓库应扫到大量 Kotlin 文件，疑似扫描根错误")
        self.assertEqual(findings, [], msg="\n".join(findings))


if __name__ == "__main__":
    unittest.main()
