package com.wxlike.mobile.core

/**
 * 连接状态（UI 层统一枚举）。
 *
 * 权威来源是 WxlikeClient 的 `LiveState`（SIGNED_OUT/OFFLINE/ONLINE，经
 * [WxlikeCore.liveInfo] 读取）；CoreHandle 事件帧只能派生 Online/Offline/Reconnecting，
 * 作为通用通道的辅助信号。两者在 Repository/UI 层合并，不使用定时器假装在线。
 */
enum class ConnectionState { Unknown, Online, Reconnecting, Offline, Unauthorized }
