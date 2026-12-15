package com.wxlike.mobile.ui.v2.pages.auth

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxTextField
import com.wxlike.mobile.ui.v2.domain.auth.AuthQrTicket
import com.wxlike.mobile.ui.v2.domain.auth.AuthSmsChallenge

/** 仅在输入行底部画 0.5dp 分割线（公共层无 bottom-border 修饰符，页面内私有实现）。 */
internal fun Modifier.bottomHairline(color: Color = WxColor.hair): Modifier = this.drawBehind {
    val h = 0.5.dp.toPx()
    drawRect(
        color = color,
        topLeft = Offset(0f, size.height - h),
        size = Size(size.width, h),
    )
}

/** 短信验证码表单：+86 前缀 + 11 位手机号、6 位验证码、重发倒计时与登录按钮。 */
@Composable
internal fun SmsLoginForm(
    phone: String,
    onPhoneChange: (String) -> Unit,
    code: String,
    onCodeChange: (String) -> Unit,
    challenge: AuthSmsChallenge?,
    countdown: Int,
    busy: Boolean,
    error: String?,
    agreed: Boolean,
    onSendCode: () -> Unit,
    onVerify: () -> Unit,
) {
    Column(Modifier.fillMaxWidth()) {
        // 手机号：+86 前缀 + 11 位数字
        Row(
            Modifier
                .fillMaxWidth()
                .height(48.dp)
                .bottomHairline(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("+86", style = WxType.rowTitleSm)
            Spacer(Modifier.width(8.dp))
            Box(Modifier.width(1.dp).height(16.dp).background(WxColor.hairStrong))
            Spacer(Modifier.width(10.dp))
            WxTextField(
                value = phone,
                onValueChange = onPhoneChange,
                placeholder = "请输入手机号",
                keyboardType = KeyboardType.Phone,
                modifier = Modifier.weight(1f),
            )
        }

        // 验证码
        Row(
            Modifier
                .fillMaxWidth()
                .height(48.dp)
                .bottomHairline(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxTextField(
                value = code,
                onValueChange = onCodeChange,
                placeholder = "6 位验证码",
                keyboardType = KeyboardType.Number,
                modifier = Modifier.weight(1f),
            )
            val codeBtnEnabled = smsSendButtonEnabled(busy, challenge, countdown)
            Box(
                Modifier
                    .clip(RoundedCornerShape(14.dp))
                    .background(if (codeBtnEnabled) WxColor.greenSoft else WxColor.pageTint)
                    .clickable(enabled = codeBtnEnabled, onClick = onSendCode)
                    .padding(horizontal = 10.dp, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                if (busy && challenge == null) {
                    CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp, color = WxColor.green)
                } else {
                    Text(
                        smsSendButtonText(challenge, countdown),
                        style = WxType.smallButton.copy(
                            color = if (codeBtnEnabled) WxColor.greenDeep else WxColor.ink3,
                        ),
                    )
                }
            }
        }

        if (challenge != null) {
            Text(
                "验证码已发送至 ${challenge.maskedPhone}，请输入 6 位验证码",
                style = WxType.caption.copy(color = WxColor.greenDeep),
                modifier = Modifier.padding(top = 8.dp),
            )
        }

        if (error != null) {
            Text(
                error,
                style = WxType.caption.copy(color = WxColor.red),
                modifier = Modifier.padding(top = 8.dp),
            )
        }

        WxButtons.WxGreenButton(
            text = loginButtonText(busy),
            onClick = onVerify,
            enabled = smsLoginButtonEnabled(agreed, busy, challenge, code),
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 18.dp),
        )
    }
}

/** 扫码登录表单：占位二维码 / 轮询状态 / 重试轮询 / 生成按钮。 */
@Composable
internal fun QrLoginForm(
    ticket: AuthQrTicket?,
    state: String?,
    busy: Boolean,
    error: String?,
    agreed: Boolean,
    onCreate: () -> Unit,
    onRetryPoll: () -> Unit,
) {
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        if (ticket == null) {
            Box(
                Modifier
                    .size(180.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(WxColor.pageTint),
                contentAlignment = Alignment.Center,
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Icon(WxIcons.Me.QrCode, contentDescription = null, tint = WxColor.ink4, modifier = Modifier.size(40.dp))
                    Spacer(Modifier.height(8.dp))
                    Text("点击下方按钮生成登录二维码", style = WxType.caption)
                }
            }
        } else {
            // 本地 Canvas 绘制的占位二维码方块（确定性伪随机矩阵，非图片资源）
            Box(
                Modifier
                    .size(180.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(WxColor.card)
                    .border(0.5.dp, WxColor.hairStrong, RoundedCornerShape(12.dp))
                    .padding(10.dp),
            ) {
                WxQrPlaceholder(
                    seed = ticket.qrId,
                    modifier = Modifier.fillMaxSize(),
                )
                Box(
                    Modifier
                        .align(Alignment.Center)
                        .size(34.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(WxColor.green),
                    contentAlignment = Alignment.Center,
                ) {
                    Text("W", style = WxType.button)
                }
            }
            Spacer(Modifier.height(10.dp))
            Text(
                qrStatusText(state),
                style = WxType.caption.copy(
                    color = when (state) {
                        "APPROVED" -> WxColor.greenDeep
                        "EXPIRED", "REJECTED" -> WxColor.red
                        else -> WxColor.ink2
                    },
                ),
                textAlign = TextAlign.Center,
            )
        }

        if (error != null) {
            Text(
                error,
                style = WxType.caption.copy(color = WxColor.red),
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(top = 8.dp),
            )
        }

        if (ticket != null && error != null) {
            Text(
                "重试轮询",
                style = WxType.caption.copy(color = WxColor.link),
                modifier = Modifier
                    .padding(top = 8.dp)
                    .clickable(onClick = onRetryPoll),
            )
        }

        WxButtons.WxGreenButton(
            text = qrGenerateButtonText(busy, ticket),
            onClick = onCreate,
            enabled = agreed && !busy,
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 16.dp),
        )
        Text(
            "请使用已登录的 WxLike 设备扫码，二维码仅用于登录",
            style = WxType.tab.copy(color = WxColor.ink4),
            modifier = Modifier.padding(top = 10.dp),
        )
    }
}

/** 账号密码登录表单：WxLike 号 + 密码 + 登录按钮。 */
@Composable
internal fun PasswordLoginForm(
    account: String,
    onAccountChange: (String) -> Unit,
    password: String,
    onPasswordChange: (String) -> Unit,
    busy: Boolean,
    error: String?,
    agreed: Boolean,
    onLogin: () -> Unit,
) {
    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier
                .fillMaxWidth()
                .height(48.dp)
                .bottomHairline(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxTextField(
                value = account,
                onValueChange = onAccountChange,
                placeholder = "WxLike 号",
                modifier = Modifier.weight(1f),
            )
        }
        Row(
            Modifier
                .fillMaxWidth()
                .height(48.dp)
                .bottomHairline(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxTextField(
                value = password,
                onValueChange = onPasswordChange,
                placeholder = "密码",
                keyboardType = KeyboardType.Password,
                modifier = Modifier.weight(1f),
            )
        }

        if (error != null) {
            Text(
                error,
                style = WxType.caption.copy(color = WxColor.red),
                modifier = Modifier.padding(top = 8.dp),
            )
        }

        WxButtons.WxGreenButton(
            text = loginButtonText(busy),
            onClick = onLogin,
            enabled = passwordLoginButtonEnabled(agreed, busy, account, password),
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 18.dp),
        )
    }
}

/** Canvas 本地绘制的二维码方块（无图片资源、无网络图片）。 */
@Composable
internal fun WxQrPlaceholder(
    seed: String,
    modifier: Modifier = Modifier,
    fg: Color = WxColor.ink,
    bg: Color = WxColor.card,
) {
    val n = 25
    val matrix = remember(seed) { wxQrMatrix(seed, n) }
    Canvas(modifier.clip(RoundedCornerShape(8.dp)).background(bg)) {
        val cell = size.minDimension / n
        drawRect(bg)
        val inset = cell * 0.08f
        for (y in 0 until n) {
            for (x in 0 until n) {
                if (matrix[y][x]) {
                    drawRect(
                        color = fg,
                        topLeft = Offset(x * cell + inset, y * cell + inset),
                        size = Size(cell - inset * 2, cell - inset * 2),
                    )
                }
            }
        }
    }
}
