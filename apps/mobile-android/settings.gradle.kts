// WxLike 原生 Android 壳（ADR-29 D1 替代已退役的 Flutter 壳 apps/mobile）。
//
// 本工程只消费 crates/ffi 生成的 Kotlin 绑定（uniffi.wxlike_ffi）与
// cargo-ndk 产出的 libwxlike_ffi.so；不包含任何 Dart/Flutter 代码。
pluginManagement {
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "wxlike-mobile-android"
include(":app")
