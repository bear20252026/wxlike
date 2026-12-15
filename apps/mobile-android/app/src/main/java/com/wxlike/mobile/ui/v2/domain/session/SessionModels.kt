package com.wxlike.mobile.ui.v2.domain.session

/**
 * 会话/连接态域模型（B-2，照抄 A-2 三层范式）。
 *
 * 本包只放 Kotlin 值类型与纯逻辑，**禁止 import uniffi**：FFI `LiveState` 只允许出现在
 * `com.wxlike.mobile.data.session.SessionMappers`（data 层），由它投影成本文件的稳定枚举。
 * 设置页（ui/v2/pages/settings/SettingsPage*）只依赖 [SessionConnectionStatus] 与
 * [connectionStatusLabel]，不直接引用 FFI 枚举。
 */

/** 核心连接态（来源 FFI LiveState 三态 + 未知；与 CoreRepository.mapLiveState 同口径）。 */
enum class SessionConnectionStatus {
    /** 核心未给出状态（liveState 为 null）。 */
    UNKNOWN,

    /** 已连接（FFI ONLINE）。 */
    ONLINE,

    /** 离线（FFI OFFLINE）。 */
    OFFLINE,

    /** 未登录（FFI SIGNED_OUT）。 */
    SIGNED_OUT,
}

/**
 * 连接态 → 设置页「连接状态」行中文标签（与旧 旧合集·liveStateLabel 逐字一致）。
 *
 * 旧实现分支：
 * - 核心仓库为 null（[hasRepo]=false）→「核心未就绪」；
 * - 有仓库但状态为 null →「连接状态未知」；
 * - ONLINE/OFFLINE/SIGNED_OUT 分别带原始枚举名展示；
 * - 其余（理论上 FFI 枚举已穷尽，保留兜底）→ 原样状态名。
 *
 * @param status 经 data mapper 投影后的域状态；null 表示 liveState 尚未发射/为 null。
 * @param hasRepo 当前是否持有 CoreRepository（LocalWxRepository 非空）。
 */
fun connectionStatusLabel(status: SessionConnectionStatus?, hasRepo: Boolean): String = when {
    !hasRepo -> "核心未就绪"
    status == null -> "连接状态未知"
    status == SessionConnectionStatus.ONLINE -> "已连接（ONLINE）"
    status == SessionConnectionStatus.OFFLINE -> "离线（OFFLINE）"
    status == SessionConnectionStatus.SIGNED_OUT -> "未登录（SIGNED_OUT）"
    else -> status.name
}
