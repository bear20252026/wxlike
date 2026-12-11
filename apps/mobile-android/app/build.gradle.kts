import org.gradle.api.GradleException

// WxLike 原生 Android 壳（ADR-29 D1）。
//
// 唯一 Rust 核心：crates/ffi 的 CoreHandle（UniFFI 生成 Kotlin 绑定 +
// cargo-ndk 产出 libwxlike_ffi.so）。本模块不包含 Dart/Flutter，也不自带
// 第二套发送队列：消息/outbox 真相在 Rust core（client-native Session）。
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// 仓库根：rootProject=apps/mobile-android，上两级（mobile-android -> apps -> wxlike-audit）。
val repoRoot: java.io.File = rootProject.projectDir.parentFile!!.parentFile!!
// crates/ffi/regenerate.sh 的产物（gitignored，不提交）。
val ffiGeneratedDir: java.io.File = repoRoot.resolve("crates/ffi/generated/kotlin")

android {
    namespace = "com.wxlike.mobile"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.wxlike.mobile"
        minSdk = 26
        targetSdk = 35
        versionCode = 4
        versionName = "0.2.2-ui"

        // 与 scripts/build-rust.sh 产出的 ABI 对齐。
        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }

        // 模拟器访问宿主机回环用 10.0.2.2；真机请在登录页改成开发机局域网 IP。
        // 运行时优先读 SharedPreferences（登录页可改），这里只是缺省值。
        buildConfigField("String", "DEFAULT_SERVER_URL", "\"http://10.0.2.2:8099\"")
        buildConfigField("String", "DEFAULT_DEVICE_ID", "\"android-native-dev\"")
        buildConfigField("String", "FFI_LIBRARY_NAME", "\"wxlike_ffi\"")
    }

    buildTypes {
        release {
            // 本轮不产出签名 APK；release 仍开混淆，规则见 proguard-rules.pro。
            isMinifyEnabled = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
        debug {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    // 直接把 regenerate.sh 生成的 Kotlin 绑定目录作为源码根接入（包名 uniffi.wxlike_ffi）。
    // 注意：不要再把 copy 目标目录也加进来，否则同一批 .kt 会被编译两次（duplicate class）。
    sourceSets {
        getByName("main") {
            java.srcDir(ffiGeneratedDir)
        }
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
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

tasks.named("preBuild") {
    dependsOn(checkFfiBindings)
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2024.12.01")
    implementation(composeBom)

    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.8.7")

    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")

    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")

    // UniFFI 生成代码依赖 JNA（com.sun.jna.*）。5.14.0 是验收文档确认可解析
    // com.sun.jna.internal.Cleaner.register 的版本；必须用 @aar 取 Android 原生库。
    implementation("net.java.dev.jna:jna:5.14.0@aar")

    debugImplementation("androidx.compose.ui:ui-tooling")

    // 首页三态（loading/empty/error）等纯逻辑回归测试：JVM 单测，不需要仪器/模拟器。
    testImplementation("junit:junit:4.13.2")
}
