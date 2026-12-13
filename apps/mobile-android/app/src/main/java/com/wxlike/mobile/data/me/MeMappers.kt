package com.wxlike.mobile.data.me

import com.wxlike.mobile.ui.v2.domain.me.MeProfile
import uniffi.wxlike_ffi.FfiProfile

/**
 * 「我」页 / 资料编辑线 FFI → domain 映射（架构边界 D6：只有 data 层允许 import uniffi）。
 *
 * UI 层只消费 `ui.v2.domain.me.*`；FFI 字段改名/枚举调整只影响本文件。
 * 与 A-1 `data/chat/ChatMappers.kt` 同范式：扩展函数 + 纯投影，不做 IO。
 *
 * 注意：FfiProfile 虽含 gender/region/phone 字段，但当前 MePage/ProfileEditPage 不展示、
 * 不编辑它们（页面固定显示「服务端未提供」），故这里只投影 UI 实际使用的
 * userId/name/avatar/signature，避免把未用 FFI 字段泄漏进 domain 契约。
 */
fun FfiProfile.toMeDomainProfile(): MeProfile = MeProfile(
    userId = userId,
    name = name,
    avatar = avatar,
    signature = signature,
)
