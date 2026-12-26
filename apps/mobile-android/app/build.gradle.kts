import org.gradle.api.GradleException
import java.io.File
import java.util.Properties

// WxLike 原生 Android 壳（ADR-29 D1）。
//
// 唯一 Rust 核心：crates/ffi 的 WxlikeClient（UniFFI 生成 Kotlin 绑定 +
// cargo-ndk 产出 libwxlike_ffi.so）。CoreHandle 第二内核已删除；本模块不包含
// Dart/Flutter，也不自带第二套发送队列：消息/outbox/实时事件真相都在 Rust core。
plugins {
    id("com.android.application")
    // AGP 9 内置 Kotlin：不再 apply org.jetbrains.kotlin.android（KGP 由 AGP 内置提供）。
    id("org.jetbrains.kotlin.plugin.compose")
}

// 仓库根：rootProject=apps/mobile-android，上两级（mobile-android -> apps -> wxlike-audit）。
val repoRoot: File = rootProject.projectDir.parentFile!!.parentFile!!
// crates/ffi/regenerate.sh 的产物（gitignored，不提交）。
val ffiGeneratedDir: File = repoRoot.resolve("crates/ffi/generated/kotlin")

// ---- Release 签名材料解析（密钥绝不入库）----
// 来源优先级：环境变量 WXLIKE_KEYSTORE_* 覆盖 apps/mobile-android/keystore.properties。
// keystore.properties 由 keystore.properties.example 复制填写，且应被 .gitignore 忽略
// （.gitignore 一行补丁见 docs/release/gitignore-keystore.patch.txt）。
// 缺材料时不影响 debug 构建；只有真正请求 release 打包任务时才在任务图阶段明确失败。
val keystorePropertiesFile: File = rootProject.projectDir.resolve("keystore.properties")
val keystoreProps = Properties().apply {
    if (keystorePropertiesFile.isFile) {
        keystorePropertiesFile.inputStream().use { load(it) }
    }
}

fun releaseSecret(propertyKey: String, envName: String): String? =
    System.getenv(envName)?.takeIf { it.isNotBlank() }
        ?: keystoreProps.getProperty(propertyKey)?.takeIf { it.isNotBlank() }

val releaseStorePath: String? = releaseSecret("storeFile", "WXLIKE_KEYSTORE_PATH")
val releaseStorePassword: String? = releaseSecret("storePassword", "WXLIKE_STORE_PASSWORD")
val releaseKeyAlias: String? = releaseSecret("keyAlias", "WXLIKE_KEY_ALIAS")
val releaseKeyPassword: String? = releaseSecret("keyPassword", "WXLIKE_KEY_PASSWORD")

val releaseSigningReady: Boolean =
    !releaseStorePath.isNullOrBlank() &&
        !releaseStorePassword.isNullOrBlank() &&
        !releaseKeyAlias.isNullOrBlank() &&
        !releaseKeyPassword.isNullOrBlank()

// storeFile 相对路径相对 apps/mobile-android（rootProject.projectDir）解析；绝对路径原样使用。
val releaseStoreFile: File? = releaseStorePath?.let { p ->
    val f = File(p)
    if (f.isAbsolute) f else rootProject.projectDir.resolve(p)
}

android {
    namespace = "com.wxlike.mobile"
    // AGP 9.5 最高主 API 为 37；但 Compose BOM 2026.12.00 拉入的 Compose 1.13.1
    // 要求 minCompileSdk=37.1（CI run 50322433867 的 :app:checkDebugAarMetadata 实证：
    // animation/foundation/ui 1.13.1 均要求 compile against 37.1+，当前 android-37.0）。
    // 按官方扩展块语法声明 minorApiLevel=1（对应 platforms;android-37.1）；
    // targetSdk 仍为 37（运行时行为，与 compileSdk  minor 无关）。
    compileSdk {
        version = release(37) {
            minorApiLevel = 1
        }
    }

    defaultConfig {
        applicationId = "com.wxlike.mobile"
        minSdk = 26
        targetSdk = 37
        versionCode = 9
        versionName = "0.6.1"

        // 与 scripts/build-rust.sh 产出的 ABI 对齐。
        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }

        // 内部验收包预填公网服务器；登录页仍可改，SharedPreferences 优先。
        buildConfigField("String", "DEFAULT_SERVER_URL", "\"http://175.178.227.196:8099\"")
        buildConfigField("String", "DEFAULT_DEVICE_ID", "\"android-native-dev\"")
        buildConfigField("String", "FFI_LIBRARY_NAME", "\"wxlike_ffi\"")
        // FCM：凭据只从构建环境注入，不入库；四项缺省时壳不初始化 Firebase（推送关闭，不伪造）。
        fun fcmField(name: String): String =
            "\"${System.getenv(name)?.trim().orEmpty().replace("\\", "").replace("\"", "")}\""
        buildConfigField("String", "FCM_APPLICATION_ID", fcmField("WXLIKE_FCM_APP_ID"))
        buildConfigField("String", "FCM_API_KEY", fcmField("WXLIKE_FCM_API_KEY"))
        buildConfigField("String", "FCM_PROJECT_ID", fcmField("WXLIKE_FCM_PROJECT_ID"))
        buildConfigField("String", "FCM_SENDER_ID", fcmField("WXLIKE_FCM_SENDER_ID"))
    }

    signingConfigs {
        create("release") {
            // 仅在四项材料齐备时填充；缺项时不写 null 字段（避免 AGP 含糊 NPE），
            // 真正执行 release 打包时由文件末尾的 taskGraph.whenReady 给出可操作错误。
            if (releaseSigningReady && releaseStoreFile?.isFile == true) {
                storeFile = releaseStoreFile
                storePassword = releaseStorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
            }
        }
    }

    buildTypes {
        release {
            // release 开混淆 + 资源压缩；规则见 proguard-rules.pro（保留 UniFFI/JNI/JNA）。
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
            // 材料齐备才绑定签名；缺失时 release 任务在 whenReady 阶段失败并提示，
            // 不会静默产出未签名 release 包。
            if (releaseSigningReady) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
        debug {
            // debug 用 AGP 自动生成的 debug keystore 签名，与 release 材料完全无关。
            isMinifyEnabled = false
        }
    }

    // ABI 策略（二选一，当前选 universal 单 APK）：
    //   false（当前）= 一个 APK 合入 arm64-v8a / armeabi-v7a / x86_64 三套 .so，
    //                  内部侧载验收最简单、CI 产物与 verify-artifacts 命名简单；
    //                  代价是包体较大（三套原生库）。
    //   true         = 按 ABI 拆包（splits.abi），体积更小，适合上架 Google Play；
    //                  启用时需同步 scripts/mobile/build-android-so.sh 与
    //                  .github/workflows/android-release.yml 的上传/校验逻辑。
    splits {
        abi {
            isEnable = false
            // 启用 splits 时的模板（与 defaultConfig.ndk.abiFilters 对齐）：
            // reset()
            // include("arm64-v8a", "armeabi-v7a", "x86_64")
            // isUniversalApk = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    // 直接把 regenerate.sh 生成的 Kotlin 绑定目录作为源码根接入（包名 uniffi.wxlike_ffi）。
    // 注意：不要再把 copy 目标目录也加进来，否则同一批 .kt 会被编译两次（duplicate class）。
    // AGP 9 内置 Kotlin：Kotlin 源目录必须走 android.sourceSets.kotlin；
    // 旧的 java.srcDir(...) 接入 .kt 在 built-in Kotlin 下不受支持（官方迁移步骤 4）。
    sourceSets {
        getByName("main") {
            // AGP 9 built-in Kotlin：Kotlin 源目录走 android.sourceSets.kotlin；
            // AGP 9.5 的 directories 为 MutableSet<String>（CI 编译报错实证），
            // 故用绝对路径字符串 add（kotlin.srcDir 已在 Gradle 9.6 弃用）。
            kotlin.directories.add(ffiGeneratedDir.absolutePath)
        }
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

// AGP 9 内置 Kotlin：原 android.kotlinOptions{} 已迁移为顶层 kotlin.compilerOptions{}。
// 官方迁移文档：built-in Kotlin 下 jvmTarget 默认继承 android.compileOptions.targetCompatibility
// （本工程为 17）；此处仍显式声明 JVM_17，避免歧义并与 Java 17 对齐。
kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

// 绑定缺失时快速失败并给出确切前置命令，而不是在编译期报一堆 unresolved。
val checkFfiBindings by tasks.registering {
    group = "ffi"
    description = "确认 crates/ffi/generated/kotlin 已由 regenerate.sh 生成"
    doLast {
        if (!ffiGeneratedDir.isDirectory) {
            throw GradleException(
                "缺少 UniFFI Kotlin 绑定：$ffiGeneratedDir\n" +
                    "请先在仓库根执行：\n" +
                    "  cargo build -p wxlike-ffi --features bindgen\n" +
                    "  crates/ffi/regenerate.sh\n" +
                    "然后再构建本工程。",
            )
        }
        val ktFiles = ffiGeneratedDir.walkTopDown().filter { it.extension == "kt" }.toList()
        if (ktFiles.isEmpty()) {
            throw GradleException(
                "绑定目录存在但没有 .kt 文件：$ffiGeneratedDir；请重跑 crates/ffi/regenerate.sh。",
            )
        }
    }
}

// .so 缺失时快速失败：jniLibs 被 .gitignore 忽略，单跑 ./gradlew assembleDebug
// 会产出能安装但运行时 UnsatisfiedLinkError 的 APK。必须在打包前确认三 ABI
// 的 libwxlike_ffi.so 已由 build-rust.sh 产出且非空。
val checkNativeLibs by tasks.registering {
    group = "ffi"
    description = "确认三 ABI 的 libwxlike_ffi.so 已由 build-rust.sh 生成且非空"
    doLast {
        val abis = listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        val jniRoot = rootProject.projectDir.resolve("app/src/main/jniLibs")
        val missing = abis.filter { abi ->
            val lib = File(jniRoot, "$abi/libwxlike_ffi.so")
            !lib.isFile || lib.length() == 0L
        }
        if (missing.isNotEmpty()) {
            throw GradleException(
                "缺少原生库 libwxlike_ffi.so（ABI：${missing.joinToString("、")}），" +
                    "拒绝产出运行时必然 UnsatisfiedLinkError 的 APK。\n" +
                    "请先在仓库根执行：\n" +
                    "  bash scripts/mobile/build-android-so.sh debug\n" +
                    "（或 cd apps/mobile-android && bash scripts/build-rust.sh debug）",
            )
        }
    }
}

tasks.named("preBuild") {
    dependsOn(checkFfiBindings, checkNativeLibs)
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2026.12.00")
    implementation(composeBom)

    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.11.1")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")

    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")

    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")

    // UniFFI 生成代码依赖 JNA（com.sun.jna.*）。5.14.0 曾是验收文档（docs/mobile-acceptance.md）
    // 确认可解析 com.sun.jna.internal.Cleaner.register 的版本；现升级到 5.19.1（Maven Central 已核实
    // jna-5.19.1.aar 存在，且 aar 内仍含 com/sun/jna/internal/Cleaner.class 与
    // arm64-v8a/armeabi-v7a/x86_64 原生库）。5.19.1 在本工程的可解析性与运行时以 CI mobile-android
    // 的 testDebugUnitTest + assembleDebug 实测为准（云主机不编译，不在此宣称已验证）。
    // 必须用 @aar 取 Android 原生库。
    implementation("net.java.dev.jna:jna:5.19.1@aar")

    // FCM：仅用于获取/刷新设备 token 与接收高优先级 data 消息；FirebaseApp 由
    // WxlikeApp 用 BuildConfig 环境注入项代码初始化，不依赖 google-services.json 插件。
    implementation(platform("com.google.firebase:firebase-bom:33.7.0"))
    implementation("com.google.firebase:firebase-messaging")

    debugImplementation("androidx.compose.ui:ui-tooling")

    // 首页三态（loading/empty/error）等纯逻辑回归测试：JVM 单测，不需要仪器/模拟器。
    testImplementation("junit:junit:4.13.2")
}

// 仅当任务图确实包含 release 打包/签名任务时才校验签名材料；
// assembleDebug / testDebugUnitTest / compileDebugKotlin 等 debug 任务不受影响。
gradle.taskGraph.whenReady {
    val wantsReleasePackaging = allTasks.any { task ->
        val name = task.name.lowercase()
        val packagingPrefix = name.startsWith("assemble") ||
            name.startsWith("bundle") ||
            name.startsWith("package") ||
            name.startsWith("sign") ||
            name.startsWith("install")
        packagingPrefix && name.contains("release")
    }
    if (!wantsReleasePackaging) return@whenReady

    if (!releaseSigningReady) {
        val missing = buildList {
            if (releaseStorePath.isNullOrBlank()) add("storeFile（环境变量 WXLIKE_KEYSTORE_PATH 或 keystore.properties: storeFile）")
            if (releaseStorePassword.isNullOrBlank()) add("storePassword（WXLIKE_STORE_PASSWORD / storePassword）")
            if (releaseKeyAlias.isNullOrBlank()) add("keyAlias（WXLIKE_KEY_ALIAS / keyAlias）")
            if (releaseKeyPassword.isNullOrBlank()) add("keyPassword（WXLIKE_KEY_PASSWORD / keyPassword）")
        }
        throw GradleException(
            "release 构建缺少签名材料：${missing.joinToString("、")}。\n" +
                "请二选一提供（切勿把真实密钥提交进仓库）：\n" +
                "  A. 复制 apps/mobile-android/keystore.properties.example 为 " +
                "apps/mobile-android/keystore.properties 并填写（该文件不入库）；\n" +
                "  B. 设置环境变量 WXLIKE_KEYSTORE_PATH / WXLIKE_STORE_PASSWORD / " +
                "WXLIKE_KEY_ALIAS / WXLIKE_KEY_PASSWORD（CI 由 GitHub Secrets 注入）。\n" +
                "生成 keystore 示例：\n" +
                "  keytool -genkeypair -v -keystore wxlike-release.jks -keyalg RSA " +
                "-keysize 2048 -validity 10000 -alias wxlike-release\n" +
                "debug 构建（assembleDebug）使用 AGP 自动 debug key，不受此限制。",
        )
    }
    if (releaseStoreFile?.isFile != true) {
        throw GradleException(
            "release 签名 storeFile 不存在：配置值=${releaseStorePath}，" +
                "解析路径=${releaseStoreFile}。请检查 WXLIKE_KEYSTORE_PATH 或 " +
                "keystore.properties 的 storeFile（相对路径相对 apps/mobile-android）。",
        )
    }
}
