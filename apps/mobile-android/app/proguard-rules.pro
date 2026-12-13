# WxLike Android release 混淆/资源压缩规则（isMinifyEnabled + isShrinkResources）。
# 目标：保留 UniFFI/JNI/JNA 反射链路与本壳包入口，避免 release 运行时 ClassNotFoundException。
# 说明：app 模块是应用模块（非 library），本文件即 AGP 实际引用的 proguardFiles；
#       不存在独立 consumer-rules 模块，故无需另建 consumer-rules.pro。

# ---- UniFFI 生成的 Kotlin 绑定（包名 uniffi.wxlike_ffi）----
# 绑定通过 JNA 按名字反射调用 Rust 符号，必须整体保留。
-keep class uniffi.wxlike_ffi.** { *; }
-keepclassmembers class uniffi.wxlike_ffi.** {
    *;
}

# ---- JNA：回调接口、Structure、Library、Native 方法不能被混淆/裁剪 ----
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.Callback { *; }
-keep class * extends com.sun.jna.Structure { *; }
-keep class * extends com.sun.jna.Library { *; }
-keepclasseswithmembernames class * {
    native <methods>;
}
-dontwarn java.awt.**
-dontwarn com.sun.jna.platform.**

# ---- Kotlin 元数据 / 协程 ----
-keepattributes RuntimeVisibleAnnotations, RuntimeVisibleParameterAnnotations, Signature, InnerClasses, EnclosingMethod, Exceptions, *Annotation*
-dontwarn kotlinx.coroutines.**

# ---- 本应用壳包（namespace=com.wxlike.mobile）----
# Compose 入口、Application、MainActivity 由 manifest 引用（AGP 默认已保留）；
# core/data/di 适配层存在经 UniFFI 回调与反射访问的可能，内部验收 release 包保守保留整个壳包。
-keep class com.wxlike.mobile.** { *; }
-keepclassmembers class com.wxlike.mobile.** {
    <init>(...);
    public *** *(...);
}

# ---- UniFFI/JNA 可能引用的可选 JVM 依赖，缺失时不阻断混淆 ----
-dontwarn org.slf4j.**
-dontwarn javax.annotation.**
