package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 账号安全（WxPage.ACCOUNT_SECURITY 路由）：BLOCKED。
 * 密码修改/设备管理/应急联系人/登录保护均无 FFI 方法与服务端路由；
 * 现有登录仅 register/login/logout/sms/qr，不覆盖账号安全域。
 */
@Composable
fun AccountSecurityPage(nav: WxNav) {
    WxBlockedScreen(
        title = "账号安全",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 account.security.* 方法（改密/设备管理/应急联系人/登录保护均未导出）；服务端无对应路由。",
        detail = "当前版本不显示伪造的“已设置”状态，也不执行无通道的安全写操作。",
        blockedRows = listOf(
            "修改密码" to "改密缺 FFI account.changePassword 与服务端路由，当前不可用",
            "登录设备管理" to "设备列表/下线缺 FFI session.devices 与服务端路由，当前不可用",
            "应急联系人" to "应急联系人缺 FFI account.emergency 与服务端路由，当前不可用",
            "登录保护" to "保护开关无 settings/security FFI 持久化，当前不可用",
        ),
    )
}
