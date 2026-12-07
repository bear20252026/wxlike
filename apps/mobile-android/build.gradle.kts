// 根工程：只声明插件版本，不在此 apply（各模块自行 apply）。
plugins {
    id("com.android.application") version "8.7.3" apply false
    id("org.jetbrains.kotlin.android") version "2.0.21" apply false
    // Kotlin 2.0 起 Compose 编译器是独立 Gradle 插件。
    id("org.jetbrains.kotlin.plugin.compose") version "2.0.21" apply false
}
