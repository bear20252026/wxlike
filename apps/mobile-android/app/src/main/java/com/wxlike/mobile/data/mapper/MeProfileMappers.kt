package com.wxlike.mobile.data.mapper

import com.wxlike.mobile.data.model.MeProfileUiModel
import uniffi.wxlike_ffi.FfiProfile

/**
 * 「我」页头部 FFI → UiModel 映射（架构边界 D6：只有 data 层允许 import uniffi）。
 * FfiProfile 无 wxId 字段，[MeProfileUiModel.wxId] 固定为空，绝不臆造微信号。
 */
fun FfiProfile.toMeProfile(): MeProfileUiModel = MeProfileUiModel(
    userId = userId,
    displayName = name.takeIf { it.isNotBlank() } ?: userId,
    avatar = avatar,
    signature = signature,
    wxId = "",
)
