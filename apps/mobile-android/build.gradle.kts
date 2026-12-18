// 根工程：只声明插件版本，不在此 apply（各模块自行 apply）。
//
// AGP 9 起内置 Kotlin（built-in Kotlin，AGP 9.0+ 默认开启）：
//   - 不再声明/应用 org.jetbrains.kotlin.android，KGP 由 AGP 内置提供；
//   - 保留 org.jetbrains.kotlin.plugin.compose（Compose 编译器独立插件）2.5.0，
//     其版本 >= 2.2.10，Gradle 会据此把内置 KGP 自动对齐到 2.5.0
//     （见官方「Migrate to built-in Kotlin」：top-level plugins 声明的
//      org.jetbrains.kotlin.plugin.compose 版本 >= 2.2.10 时自动对齐 KGP）。
plugins {
    id("com.android.application") version "9.5.3" apply false
    // Kotlin 2.0 起 Compose 编译器是独立 Gradle 插件；版本与 Kotlin 2.5.0 对齐。
    id("org.jetbrains.kotlin.plugin.compose") version "2.5.0" apply false
}
