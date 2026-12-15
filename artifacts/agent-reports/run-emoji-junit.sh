#!/usr/bin/env bash
# 纯 JVM 跑 emoji 链路 JUnit4 测试：kotlinc embeddable 编译 + JUnitCore 运行。
set -euo pipefail
WT=/home/user/Doubao/chats/38455306599034882/wt/prefill
SRC=$WT/apps/mobile-android/app/src
CACHE=/home/user/.gradle/caches/modules-2/files-2.1
CP_STDLIB=$CACHE/org.jetbrains.kotlin/kotlin-stdlib/2.0.21/618b539767b4899b4660a83006e052b63f1db551/kotlin-stdlib-2.0.21.jar
CP_CORO=$CACHE/org.jetbrains.kotlinx/kotlinx-coroutines-core-jvm/1.9.0/9beade4c1c1569e4f36cbd2c37e02e3e41502601/kotlinx-coroutines-core-jvm-1.9.0.jar
CP_JUNIT=$CACHE/junit/junit/4.13.2/8ac9e16d933b6fb43bc7f576336b8f4d7eb5ba12/junit-4.13.2.jar
CP_HAMCREST=$CACHE/org.hamcrest/hamcrest-core/1.3/42a25dc3219429f0e5d060061f71acb49bf010a0/hamcrest-core-1.3.jar
COMPILER=$CACHE/org.jetbrains.kotlin/kotlin-compiler-embeddable/2.0.21/79346ed53db48b18312a472602eb5c057070c54d/kotlin-compiler-embeddable-2.0.21.jar
CP_TROVE=$CACHE/org.jetbrains.intellij.deps/trove4j/1.0.20200330/3afb14d5f9ceb459d724e907a21145e8ff394f02/trove4j-1.0.20200330.jar
CP_ANNOTATIONS=$CACHE/org.jetbrains/annotations/23.0.0/8cc20c07506ec18e0834947b84a864bfc094484e/annotations-23.0.0.jar
CP_SCRIPT_RT=$CACHE/org.jetbrains.kotlin/kotlin-script-runtime/2.0.21/c9b044380ad41f89aa89aa896c2d32a8c0b2129d/kotlin-script-runtime-2.0.21.jar
OUT=/home/user/.doubao/agent_mode/workspace/.sessions/38455306599034882/agents/s_000BbTOsY3T/emoji-test-classes
export JAVA_HOME=/home/user/toolchains/jdk17
rm -rf "$OUT"; mkdir -p "$OUT"

"$JAVA_HOME/bin/java" -cp "$COMPILER:$CP_STDLIB:$CP_CORO:$CP_TROVE:$CP_ANNOTATIONS:$CP_SCRIPT_RT" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler \
  -classpath "$CP_STDLIB:$CP_JUNIT:$CP_HAMCREST" \
  -d "$OUT" \
  "$SRC/main/java/com/wxlike/mobile/data/EmojiTokenLogic.kt" \
  "$SRC/test/java/com/wxlike/mobile/data/EmojiTokenLogicTest.kt" \
  "$SRC/test/java/com/wxlike/mobile/data/EmojiRecentRepositoryTest.kt"

"$JAVA_HOME/bin/java" -cp "$OUT:$CP_STDLIB:$CP_JUNIT:$CP_HAMCREST" org.junit.runner.JUnitCore \
  com.wxlike.mobile.data.EmojiTokenLogicTest \
  com.wxlike.mobile.data.EmojiRecentRepositoryTest
