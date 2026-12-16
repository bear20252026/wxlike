package com.wxlike.mobile.core

/**
 * 连接状态（UI 层统一枚举）。
 *
 * 权威来源是 WxlikeClient 的 `LiveState`（SIGNED_OUT/OFFLINE/ONLINE，经
 * [WxlikeCore.liveState] 流 / [WxlikeCore.liveInfo] 读取）；data 层用
 * CoreRepository.mapLiveState 投影成本枚举。不使用定时器假装在线。
 */
enum class ConnectionState { Unknown, Online, Reconnecting, Offline, Unauthorized }
