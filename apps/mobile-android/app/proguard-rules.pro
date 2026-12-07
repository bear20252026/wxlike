# UniFFI 生成的 Kotlin 绑定通过 JNA 按名字反射调用 Rust 符号，必须保留。
-keep class uniffi.wxlike_ffi.** { *; }
-keepclassmembers class uniffi.wxlike_ffi.** {
    *;
}

# JNA：回调接口、Structure、Native 方法不能被混淆/裁剪。
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.Callback { *; }
-keep class * extends com.sun.jna.Structure { *; }
-dontwarn java.awt.**
-dontwarn com.sun.jna.platform.**

# Kotlin 元数据 / 协程
-keepattributes RuntimeVisibleAnnotations, RuntimeVisibleParameterAnnotations, Signature, InnerClasses
-dontwarn kotlinx.coroutines.**

# 本应用的 Compose 入口与 Application 由 manifest 引用，AGP 默认规则已保留；
# 这里显式保留 core 适配层的公开入口，便于日志/反射排查。
-keep class com.wxlike.mobile.core.** { *; }
