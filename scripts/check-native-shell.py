#!/usr/bin/env python3
"""原生壳边界静态守卫（android 线，第二波 2026-12-19）。

边界原则（权威表述见 ``docs/architecture/17-native-shell-boundary.md``，
并对齐 ``docs/architecture/12-code-map-and-boundaries.md`` §1 五平面 / D6 / R1-R2
与 PR #599 拟补的 §0.1「native/Rust 权责」）：

* native 壳（Kotlin/Compose、Swift）**只拥有** presentation（UI/导航/状态投影）、
  lifecycle（Activity/ViewModel/进程前后台）、permissions（运行时权限）、
  OS 集成（通知、分享、相机、剪贴板、Keystore、薄网络传输适配等）。
* product state（会话/消息/好友/钱包/订单等权威状态）、校验（输入/权限/幂等/一致性）、
  策略（红包、群管理、风控、会话刷新轮换等业务规则）**全部在 Rust**
  （``crates/ffi`` 经 UniFFI 导出 + ``crates/*`` 核心），native 不得持有第二份业务真值。

本守卫是**前向硬闸**：只拦机械可判定、且当前 ``origin/main`` 为 0 的越界构造。
仓内既有的 Kotlin 策略/状态机/仓储（如 ``ui/v2/domain/money/RedPacketPolicy.kt``、
``ui/v2/pages/contacts/GroupManagePolicy.kt``、``core/session/SessionRefreshCoordinator.kt``、
``data/CoreRepository.kt``）是**真实存在的过渡实现**，由
``docs/ops/kotlin-logic-burndown-2026-12-19.md`` 逐文件台账分级（迁/留/待定），
**不在本守卫自动判红**——否则守卫对 main 不可能为绿。守卫负责拦住"新增"的
第二份存储 / 自带业务 HTTP 栈 / 明文密钥库 / 校验框架。

扫描范围
--------
* 默认只扫 ``apps/mobile-android/app/src/main/java/**/*.kt``（生产源码）。
* 测试源码 ``apps/mobile-android/app/src/test/java/**/*.kt`` **默认不扫**：
  测试会故意构造越界 fixture 与断言（见 ``scripts/tests/test_check_native_shell.py``），
  扫测试会产生噪声；需要时加 ``--include-tests`` 一并扫描。

规则（每条违规输出 ``repo-relative/path:line: [类别] 说明``，退出码 1）
--------------------------------------------------------------------
1. ``FORBIDDEN_IMPORT``            原生不得自带的持久化 / 业务 HTTP / 校验框架 / 明文密钥库 import。
2. ``JDK_HTTP_OUTSIDE_ADAPTER``     ``java.net.HttpURLConnection``/``java.net.URL`` 只允许出现在
                                   已登记的薄传输适配器目录（会话刷新、通话/收藏信令，均在 data/core 层）。
3. ``SQL_IN_SOURCE``                Kotlin 源码直接写产品库 SQL（等于在壳里建第二份存储）。
4. ``PLAINTEXT_SECRET_PERSIST``     明文把 token/secret/password/credential 写进 SharedPreferences。

用法
----
    python3 scripts/check-native-shell.py                 # 扫仓库根（默认脚本上级目录）
    python3 scripts/check-native-shell.py --root DIR      # 扫任意根（单测注入临时根）
    python3 scripts/check-native-shell.py --include-tests # 同时扫测试源码

退出码：0 干净；1 发现违规；2 守卫自身无法运行（如扫描目录缺失）。

注意：本脚本是语法级静态扫描（不调用 gradle/kotlinc），CI gate 为唯一权威；
``apps/mobile-android`` 业务源码只读，不做任何修改。
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

SCAN_MAIN_REL = Path("apps/mobile-android/app/src/main/java")
SCAN_TEST_REL = Path("apps/mobile-android/app/src/test/java")

# ---------------------------------------------------------------------------
# 规则 1：禁止 import 前缀（native 不得自带的能力族）。
# 键为 FQN 前缀（以 '.' 结尾），值为 (类别, 理由)。
# 选择依据：2026-12-19 对 origin/main=b811bad 的全量 import 普查，下列前缀当前 0 命中；
# 仓内现有网络/加密仅用 JDK 薄适配（java.net.HttpURLConnection / javax.crypto /
# java.security.KeyStore），不属于本规则禁止的"自带重型栈"。
# ---------------------------------------------------------------------------
FORBIDDEN_IMPORTS: dict[str, tuple[str, str]] = {
    # —— 第二份产品状态存储 / SQL：product state 权威在 Rust（FFI client.db）——
    "androidx.room.": ("FORBIDDEN_IMPORT", "Room 本地数据库：产品状态持久化归 Rust，壳不得建第二份 DB"),
    "androidx.sqlite.": ("FORBIDDEN_IMPORT", "androidx.sqlite：产品库持久化归 Rust，壳不得直连 SQLite"),
    "android.database.sqlite.": ("FORBIDDEN_IMPORT", "android.database.sqlite：壳不得直接操作产品 SQLite"),
    "java.sql.": ("FORBIDDEN_IMPORT", "JDBC(java.sql)：移动端壳不得直连关系库，持久化归 Rust"),
    "org.sqlite.": ("FORBIDDEN_IMPORT", "org.sqlite JDBC 驱动：壳不得直连产品库"),
    "com.zaxxer.hikari.": ("FORBIDDEN_IMPORT", "HikariCP 连接池：服务端/DB 能力不得进入原生壳"),
    # —— 自带业务 HTTP 栈：传输只允许薄适配器，端点策略/鉴权在 Rust ——
    "okhttp3.": ("FORBIDDEN_IMPORT", "OkHttp：原生不得自带独立业务 HTTP 栈；薄传输走 JDK 适配器并由 Rust 定策略"),
    "com.squareup.okhttp3.": ("FORBIDDEN_IMPORT", "OkHttp：原生不得自带独立业务 HTTP 栈"),
    "retrofit2.": ("FORBIDDEN_IMPORT", "Retrofit：业务端点/响应策略归 Rust，壳不得自建 Retrofit 接口层"),
    "com.squareup.retrofit2.": ("FORBIDDEN_IMPORT", "Retrofit：业务端点/响应策略归 Rust"),
    "io.ktor.": ("FORBIDDEN_IMPORT", "Ktor client：原生不得自带独立业务 HTTP 栈"),
    "org.apache.http.": ("FORBIDDEN_IMPORT", "Apache HttpClient：原生不得自带独立业务 HTTP 栈"),
    "feign.": ("FORBIDDEN_IMPORT", "OpenFeign：服务端式声明式客户端不得进入原生壳"),
    # —— 绕过 Rust 会话加密的原生密钥库 ——
    "androidx.security.crypto.": ("FORBIDDEN_IMPORT", "EncryptedSharedPreferences：会话凭证加密/存储权威在 Rust 会话层 + AndroidKeystore 薄适配，不得另起 Jetpack 密钥库"),
    "com.securepreferences.": ("FORBIDDEN_IMPORT", "SecurePreferences：绕过 Rust 会话加密的第三方密钥存储"),
    # —— 校验/策略框架：业务规则权威在 Rust ——
    "javax.validation.": ("FORBIDDEN_IMPORT", "Bean Validation：输入校验策略归 Rust，壳不得引入独立校验框架"),
    "jakarta.validation.": ("FORBIDDEN_IMPORT", "Bean Validation：输入校验策略归 Rust"),
    "org.apache.commons.validator.": ("FORBIDDEN_IMPORT", "commons-validator：校验规则归 Rust，壳不得自带校验库"),
}

# 规则 2：JDK 薄 HTTP 传输只允许出现在已登记适配器目录（相对各自 java 源根的 posix 前缀）。
JDK_HTTP_IMPORTS = {"java.net.HttpURLConnection", "java.net.URL"}
ALLOWED_JDK_HTTP_PREFIXES = (
    "com/wxlike/mobile/core/session/",          # HttpSessionRefreshGateway（会话刷新薄传输）
    "com/wxlike/mobile/data/call/",             # AndroidHttpCallSignalingGateway（通话信令薄传输；issue #637 由 ui/v2/feature 物理下沉 data）
    "com/wxlike/mobile/data/favorites/",        # AndroidHttpFavoritesGateway（收藏读取薄传输；issue #637 由 ui/v2/feature 物理下沉 data）
)

# 规则 3：Kotlin 源码内直接写产品库 SQL（行级；要求完整子句以避免注释/散文误报）。
SQL_RE = re.compile(
    r"\b(?:SELECT\s+.{0,240}?\s+FROM|INSERT\s+INTO|UPDATE\s+[A-Za-z_`\"\[\].]+\s+SET|"
    r"DELETE\s+FROM|CREATE\s+TABLE)\b",
    re.IGNORECASE,
)

# 规则 4：明文密钥落盘（同一行 putString 且键/值命中独立敏感词）。
# 前后用标识符边界，避免把 EmojiTokenLogic / tokenize 这类驼峰/下划线标识符误判。
SECRET_PUT_RE = re.compile(r"putString\s*\(", re.IGNORECASE)
SECRET_KEYWORD_RE = re.compile(
    r"(?<![A-Za-z0-9_])(?:access[_-]?token|refresh[_-]?token|token|secret|password|passwd|credential)"
    r"(?![A-Za-z0-9_])",
    re.IGNORECASE,
)

IMPORT_RE = re.compile(r"^\s*import\s+([A-Za-z_][\w.]*)")


def _is_allowed_jdk_http(rel_under_java: str) -> bool:
    return any(rel_under_java.startswith(prefix) for prefix in ALLOWED_JDK_HTTP_PREFIXES)


def check(root: Path, include_tests: bool = False) -> tuple[list[str], int]:
    """扫描 root 下的 Kotlin 源文件，返回 (违规行列表, 扫描文件数)。

    违规行格式：``repo-relative/path:line: [CATEGORY] 说明``。
    扫描目录缺失时返回 (["FATAL ..."], 0)，由 main 映射为退出码 2。
    """
    root = root.resolve()
    main_dir = root / SCAN_MAIN_REL
    if not main_dir.is_dir():
        return [f"FATAL 缺少 Kotlin 主源码目录：{main_dir.relative_to(root)}"], 0

    scan_dirs = [(main_dir, SCAN_MAIN_REL)]
    if include_tests:
        test_dir = root / SCAN_TEST_REL
        if test_dir.is_dir():
            scan_dirs.append((test_dir, SCAN_TEST_REL))

    findings: list[str] = []
    n_files = 0

    for java_root, source_rel in scan_dirs:
        for path in sorted(java_root.rglob("*.kt")):
            if not path.is_file():
                continue
            n_files += 1
            repo_rel = path.relative_to(root).as_posix()
            rel_under_java = path.relative_to(java_root).as_posix()
            try:
                lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
            except OSError as exc:
                findings.append(f"{repo_rel}:0: [READ_ERROR] 无法读取：{exc}")
                continue

            for lineno, line in enumerate(lines, start=1):
                m = IMPORT_RE.match(line)
                if m:
                    fqn = m.group(1)
                    for prefix, (category, reason) in FORBIDDEN_IMPORTS.items():
                        if fqn == prefix.rstrip(".") or fqn.startswith(prefix):
                            findings.append(f"{repo_rel}:{lineno}: [{category}] {reason}（import {fqn}）")
                            break
                    else:
                        if fqn in JDK_HTTP_IMPORTS and not _is_allowed_jdk_http(rel_under_java):
                            findings.append(
                                f"{repo_rel}:{lineno}: [JDK_HTTP_OUTSIDE_ADAPTER] "
                                f"java.net HTTP 传输只允许在薄适配器目录 {ALLOWED_JDK_HTTP_PREFIXES}；"
                                f"新的业务 HTTP 调用应走 Rust FFI/契约（import {fqn}）"
                            )
                    continue

                if SQL_RE.search(line):
                    findings.append(
                        f"{repo_rel}:{lineno}: [SQL_IN_SOURCE] 壳内直接写产品库 SQL；"
                        f"product state 持久化归 Rust，原生不得建第二份存储"
                    )

                if SECRET_PUT_RE.search(line) and SECRET_KEYWORD_RE.search(line):
                    findings.append(
                        f"{repo_rel}:{lineno}: [PLAINTEXT_SECRET_PERSIST] "
                        f"疑似明文把 token/secret/credential 写入 SharedPreferences；"
                        f"会话凭证须经 AndroidKeystore 加密并由 Rust 会话层定权威"
                    )

    return findings, n_files


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", type=Path, default=ROOT, help="仓库根（默认脚本上级目录）")
    parser.add_argument("--include-tests", action="store_true", help="同时扫描 app/src/test 测试源码")
    args = parser.parse_args(argv)

    root = args.root.resolve()
    findings, n_files = check(root, include_tests=args.include_tests)

    if findings and findings[0].startswith("FATAL"):
        for item in findings:
            print(item, file=sys.stderr)
        return 2

    if findings:
        for item in findings:
            print(item)
        print(
            f"check-native-shell: 扫描 {n_files} 个 Kotlin 文件，发现 {len(findings)} 处越界"
            f"（规则见 scripts/check-native-shell.py 头注释与 docs/architecture/17-native-shell-boundary.md）",
            file=sys.stderr,
        )
        return 1

    scope = "main+test" if args.include_tests else "main"
    print(f"check-native-shell: 扫描 {n_files} 个 Kotlin 文件（{scope}），0 越界。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
