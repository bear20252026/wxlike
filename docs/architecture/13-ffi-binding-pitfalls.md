# 13 · UniFFI 绑定生成的五个坑（本轮真实排查记录；坑 5 为 2026-12-18 补）

> 背景：`crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt` 曾长期被判定为"文件截断"，
> 表现为 `/*` 与 `*/` 数量不等、文件末尾停在一个函数中间，整包 `:app:compileDebugKotlin`
> 挂着约 1770 个错误，`assembleDebug`、APK、截图验收全部无法进行。
>
> 结论：**文件从来没有被截断**。真正的原因是两个"生成物语法被上游文本污染"的问题，
> 加上一个 Kotlin 语义冲突。修完之后错误数 1770 → 52 → 0，`assembleDebug` 通过。

## 坑 1：Rust 文档注释里的 `/*` 把 Kotlin 文件后半截吃成注释

- 位置：`crates/ffi/src/client/mod.rs`，`set_avatar` 的文档里写了
  ``content-type 为 `image/*`；失败分别…``。
- 机制：UniFFI 把 Rust `///` 文档原样搬进 Kotlin 的 KDoc `/** … */`。
  Kotlin 的块注释**可嵌套**，于是 `image/*` 里的 `/*` 打开了一层新注释，
  后面对应的 `*/` 只关掉这一层，外层 KDoc 从此不再闭合 —— 其后 8000+ 行全部变成注释内容，
  编译器随后在 EOF 报 `syntax error: Unclosed comment`，看起来就像"文件被截断"。
- 判定方法（不要靠数 `/*` 和 `*/` 的总数，`image/*`、`a/*b` 这类正常文本会干扰计数）：

  ```bash
  # 用 kotlinc 单独编译生成物，看是否只剩 JNA/依赖缺失类错误
  java -cp "<kotlin-compiler-embeddable + 依赖>" \
    org.jetbrains.kotlin.cli.jvm.K2JVMCompiler \
    -nowarn -cp "<kotlin-stdlib:coroutines:jna>" -d /tmp/kt-bind \
    crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt
  ```

  `syntax error: Missing '}'` / `Unclosed comment` 就是这类污染；只有 `unresolved reference 'jna'`
  才说明缺依赖而不是语法问题。
- 修法：**改写文档措辞，不要在会被导出的 Rust 文档里出现 `/*` 或 `*/`**。
  本例改成 "content-type 为图片类型（`image/` 前缀）"。
- 预防：新增 `#[uniffi::export]` 项时，文档里不要出现 `/*`、`*/`、未转义的 `$`（Kotlin 模板）。

## 坑 2：错误枚举的字段不能叫 `message`

- 位置：`crates/ffi/src/client/translation.rs` 的 `FfiTranslationError::Translation { code, message }`。
- 机制：UniFFI 生成 `sealed class FfiTranslationException : kotlin.Exception()`，内部类
  `Translation(val code, val message)` 与 `Throwable.message` 冲突，且生成器自己还会写
  `override val message get() = "... message=${message}"` → 自我引用。
  编译错误是 `'message' hides member of supertype 'Throwable' and needs an 'override' modifier`
  加一串 `overload resolution ambiguity`。
- 修法：字段改名（本例 `message` → `detail`，与 `WxlikeError::Commerce{code, detail}` 保持一致），
  同步改 `#[error("...")]` 模板与内部访问器。**注意 Kotlin 调用方用的是 `e.message`
  （Throwable 的属性），不是字段，所以改名不会破坏调用方。**
- 说明：`#[derive(uniffi::Record)]` 的数据类里叫 `message` 是合法的
  （如 `FfiFriendRequest.message`），只有继承 `Exception` 的错误类会冲突。

## 坑 3：别让并行的每个代理各跑一次 bindgen

- 生成需要 `cargo build -p wxlike-ffi --features bindgen`（产出 162 MB 的 cdylib）+ 再跑
  `uniffi-bindgen`，在 4 核机上要十几分钟，且会和其他 cargo 抢同一把 build 目录锁。
- 约定：**所有 FFI 编辑合并结束后统一跑一次**，然后立刻做绑定自检与整包编译。

## 标准验证序列（本轮实际跑通的那一套）

```bash
cd <worktree>
export PATH="$HOME/.cargo/bin:$PATH" OPENSSL_NO_VENDOR=1 TMPDIR=/home/user/tmp
# 1) 独立 target 目录，避开与并行代理争用默认 target 的 flock
CARGO_TARGET_DIR=/home/user/qa-ffi-target bash crates/ffi/regenerate.sh debug
# 2) 导出面自检
node scripts/mobile/verify-bindings.mjs --check-exports
# 3) 生成物语法自检（见坑 1 的命令），要求 0 error
# 4) 整包编译（仓库没有 gradlew 脚本，用工具链里的 gradle）
cd apps/mobile-android
JAVA_HOME=/home/user/toolchains/jdk17 \
ANDROID_HOME=/home/user/toolchains/android-sdk \
ANDROID_SDK_ROOT=/home/user/toolchains/android-sdk \
PATH=/home/user/toolchains/jdk17/bin:/home/user/toolchains/gradle-8.11.1/bin:$PATH \
gradle :app:compileDebugKotlin --offline --console=plain
```

本轮真实结果：`regenerate.sh debug` EXIT=0；`verify-bindings --check-exports` PASS；
生成物单独 kotlinc **0 error / 271 class**；整包 `BUILD SUCCESSFUL`（第二轮 UP-TO-DATE 30s）。

## 坑 4（运行期，不是编译期）：APK 里没有 `libwxlike_ffi.so`

`:app:assembleDebug` 成功不等于 APK 能用。`app/src/main/jniLibs/**/*.so` 被 `.gitignore` 忽略，
必须先用 `scripts/mobile/build-android-so.sh`（cargo-ndk + NDK 27.2.12479018）交叉编译出
三 ABI 的 `libwxlike_ffi.so` 再复制进 `jniLibs/<abi>/`，否则字节码里 JNA `System.loadLibrary`
一调就 `UnsatisfiedLinkError`。

自查一行：

```bash
unzip -l app/build/outputs/apk/debug/app-debug.apk | grep libwxlike_ffi.so
```

三个 ABI（arm64-v8a / armeabi-v7a / x86_64）缺一，就不是可运行包。

## 坑 5（对象生命周期，运行期）：UniFFI Object 是堆指针，GC 只清 wrapper，必须显式 `close()`

> 2026-12-18 补（基准 `origin/main` `230a187`）。本节讲清 UniFFI 对象在 Kotlin/Swift 侧的所有权语义，避免把"有 GC"误当成"native 内存会及时释放"。

### 5.1 模型：Rust 堆对象 + 外域 wrapper 指针

- 本仓导出的 UniFFI Object（如 `crates/ffi/src/client/mod.rs` 的 `WxlikeClient`、`crates/ffi/src/client/translation.rs` 的 `TranslationClient`、`crates/ffi/src/core_handle/mod.rs` 的 `CoreHandle`）在 Rust 侧是**堆上分配、由 `Arc<Self>` 持有的对象**（构造函数返回 `Result<Arc<Self>, _>`）。
- 生成的 Kotlin/Swift 绑定只持有一个指向该 Rust 对象的**裸指针**（Kotlin 侧是 `Long`/JNA 句柄，Swift 侧是 `UnsafeMutablePointer`）。外域 wrapper 本身很小，真正的内存、文件/网络句柄、回调 sink、实时会话都在 Rust 堆上。
- 外域 GC（JVM GC / Swift ARC）回收 wrapper 时，UniFFI 生成的 `Cleaner`/`deinit` 兜底逻辑会调用 Rust 的 free/drop；但 **GC 时机不确定**，Android 上 native 堆与 fd/连接不会随 Kotlin 对象不可达而立即归还，长生命周期对象（client、realtime session、event sink、core handle）若只等 GC，会出现 native 内存/连接堆积、回调仍被 Rust 持有等问题。

### 5.2 正确做法：在生命周期终点显式释放

- UniFFI 为 Object 生成外域 `close()`（Kotlin 侧实现 `AutoCloseable`；Swift 侧对应 `close()`/`deinit`）。**必须在确定的生命周期终点显式调用**：Android `ViewModel.onCleared()`、`Activity.onDestroy()`、登出/切换账号、会话销毁等；不要依赖 GC finalizer。
- 本仓 Android 壳已有正确范例：`apps/mobile-android/.../core/WxlikeCore.kt` 中 `class WxlikeCore(...) : AutoCloseable`，并在释放路径调用 `runCatching { client.close() }`（约 line 406）；Rust 侧 `WxlikeClient` 实现了 `Drop`（`crates/ffi/src/client/mod.rs` 约 line 106，停止 realtime、唤醒 sink），`CoreHandle` 另有 `dispose()`（`crates/ffi/src/core_handle/mod.rs` 约 line 432）。外域 `close()` 释放外域持有的引用后，Rust 侧在最后一个 `Arc` 释放时执行 `Drop`。
- `close()` 之后该指针失效，**不得再调用其方法**；重复 close 应幂等（壳侧用 `runCatching` 兜底）。
- 回调接口（`EventSink` 等）同样要在注销时解除注册，避免 Rust 侧持有外域回调对象导致泄漏；`close()`/`dispose()` 是解除路径之一。

### 5.3 排查信号

- 长时间运行后 native 堆（`/proc/<pid>/smaps`、`malloc` 统计）或 fd/长连接数持续上涨，而 Kotlin 堆平稳 → 多半是 Object 未显式 close。
- 登出/切号后仍收到旧会话事件、或 `UnsatisfiedLinkError`/use-after-free 类崩溃 → 检查是否在 close 后仍调用、或漏 close。

### 5.4 依据（外部官方文档，非 docs.github.com）

- UniFFI 官方手册（Object 生命周期 / `close` / 内存管理）：<https://mozilla.github.io/uniffi-rs/latest/>（访问日期 2026-12-18；具体生成方法名以本仓 `crates/ffi/regenerate.sh` 生成的 `crates/ffi/generated/kotlin` 产物为准，该目录被 `.gitignore` 忽略、本地生成不入库）。
- 本仓生成与自检入口：`crates/ffi/regenerate.sh`、`scripts/mobile/verify-bindings.mjs`。
