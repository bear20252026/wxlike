package com.wxlike.mobile.ui.v2.pages.money

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.data.money.MoneyRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.money.MoneyAmounts
import com.wxlike.mobile.ui.v2.domain.money.MoneyFriend
import com.wxlike.mobile.ui.v2.domain.money.MoneyRepository
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransfer
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransferDraft
import com.wxlike.mobile.ui.v2.domain.money.MoneyWalletBalance

private enum class TransferStage { PICK_PAYEE, ENTRY, CONFIRM, RESULT }

/**
 * 转账端到端流程（截图 0/1/2）：
 * 收款人查询 → 金额输入（整数元+角分，禁浮点）→ 说明（≤60 字实时计数）→
 * prepare（服务端返回草稿/确认令牌）→ 确认页（展示服务端返回的收款人/金额）→
 * create（幂等键复用、按钮锁）→ 结果页（已发送，等待对方收款）。
 *
 * 失败态全部来自服务端错误码（余额不足/自己转自己/非收款人/重复），不兜底假成功。
 * A-3：本页只依赖 [MoneyRepository] 与 `ui.v2.domain.money.*`，不 import uniffi；
 * FFI↔domain 映射在 data/money，适配在 ui/v2/data/money。
 */
@Composable
fun TransferFlowPage(nav: WxNav, initialPayeeId: String?) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()
    val money = remember(repo) { repo?.let { MoneyRepositoryAdapter(it) } }

    var stage by remember {
        mutableStateOf(if (initialPayeeId.isNullOrBlank()) TransferStage.PICK_PAYEE else TransferStage.ENTRY)
    }
    var payeeId by remember { mutableStateOf(initialPayeeId.orEmpty()) }
    var payeeName by remember { mutableStateOf("") }
    var payeeWxid by remember { mutableStateOf("") }
    var payeeRemark by remember { mutableStateOf("") }
    var myId by remember { mutableStateOf("") }

    // 金额输入（元字符串，键盘约束；提交时才转分）。
    var yuanInput by remember { mutableStateOf("") }
    var note by remember { mutableStateOf("") }
    var showNoteSheet by remember { mutableStateOf(false) }

    var balance by remember { mutableStateOf<MoneyWalletBalance?>(null) }
    var entryError by remember { mutableStateOf<String?>(null) }
    var preparing by remember { mutableStateOf(false) }

    // 确认页 / 创建。
    var draft by remember { mutableStateOf<MoneyTransferDraft?>(null) }
    var confirmToken by remember { mutableStateOf("") }
    var idemKey by remember { mutableStateOf("") }
    var creating by remember { mutableStateOf(false) }
    var createError by remember { mutableStateOf<String?>(null) }
    var created by remember { mutableStateOf<MoneyTransfer?>(null) }

    // 收款人资料 + 本人 id。
    LaunchedEffect(repo, payeeId) {
        val m = money ?: return@LaunchedEffect
        runCatching { m.session() }.onSuccess { myId = it.userId }
        if (payeeId.isNotBlank()) {
            runCatching { m.profile(payeeId) }.onSuccess { p ->
                payeeName = p.name.ifBlank { payeeId }
                payeeWxid = p.userId
            }
            runCatching { m.friends() }.onSuccess { friends ->
                friends.firstOrNull { it.friendId == payeeId }?.let { f ->
                    payeeRemark = f.remark
                    if (payeeName.isBlank()) payeeName = f.nickname.ifBlank { f.friendId }
                }
            }
        }
    }

    // 金额页加载真实余额（失败不阻塞输入，prepare 时服务端仍会裁定余额）。
    LaunchedEffect(repo, stage, payeeId) {
        if (stage == TransferStage.ENTRY && money != null) {
            runCatching { money.walletBalance() }.onSuccess { balance = it }
        }
    }

    if (repo == null) {
        WxScreen { WxEmpty(title = "核心未就绪", desc = "本地核心未连接，无法发起真实转账。") }
        return
    }
    val moneyRepo = money ?: return

    when (stage) {
        TransferStage.PICK_PAYEE -> PayeePicker(
            money = moneyRepo,
            onPick = { id, name, remark ->
                payeeId = id
                payeeName = name
                payeeRemark = remark
                payeeWxid = id
                entryError = null
                stage = TransferStage.ENTRY
            },
            onBack = { nav.pop() },
        )

        TransferStage.ENTRY -> EntryScreen(
            payeeName = payeeName,
            payeeRemark = payeeRemark,
            payeeWxid = payeeWxid,
            payeeId = payeeId,
            myId = myId,
            yuanInput = yuanInput,
            note = note,
            balance = balance,
            preparing = preparing,
            error = entryError,
            onBack = { nav.pop() },
            onKey = { key ->
                entryError = null
                yuanInput = appendYuanKey(yuanInput, key)
            },
            onOpenNote = { showNoteSheet = true },
            onTransfer = {
                val cents = MoneyAmounts.yuanInputToCents(yuanInput)
                if (!MoneyAmounts.isPositiveCents(cents)) {
                    entryError = "请输入正确的转账金额（大于 0，最多两位小数）"
                    return@EntryScreen
                }
                if (payeeId.isBlank()) {
                    entryError = "请先选择收款人"
                    return@EntryScreen
                }
                if (payeeId == myId) {
                    entryError = "不能给自己转账"
                    return@EntryScreen
                }
                preparing = true
                entryError = null
                scope.launch {
                    try {
                        val d = moneyRepo.transferPrepare(payeeId, cents!!, note.trim())
                        draft = d
                        confirmToken = d.confirmationToken
                        idemKey = MoneyAmounts.newIdempotencyKey("transfer")
                        createError = null
                        stage = TransferStage.CONFIRM
                    } catch (e: Throwable) {
                        entryError = MoneyFormat.commerceErrorText(e)
                        // 余额不足时刷新真实余额，供“真实余额 + 充值占位”展示。
                        runCatching { moneyRepo.walletBalance() }.onSuccess { balance = it }
                    } finally {
                        preparing = false
                    }
                }
            },
        )

        TransferStage.CONFIRM -> {
            val d = draft
            if (d == null) {
                LaunchedEffect(Unit) { stage = TransferStage.ENTRY }
            } else {
                ConfirmScreen(
                    draft = d,
                    payeeName = payeeName,
                    payeeRemark = payeeRemark,
                    payeeWxid = payeeWxid,
                    creating = creating,
                    error = createError,
                    onBack = { stage = TransferStage.ENTRY },
                    onConfirm = {
                        if (creating) return@ConfirmScreen
                        creating = true
                        createError = null
                        scope.launch {
                            try {
                                val t = moneyRepo.transferCreate(d, confirmToken, idemKey)
                                created = t
                                stage = TransferStage.RESULT
                                toast("已发送")
                            } catch (e: Throwable) {
                                // 失败保留幂等键，用户点重试时复用，不重复扣款。
                                createError = MoneyFormat.commerceErrorText(e)
                            } finally {
                                creating = false
                            }
                        }
                    },
                )
            }
        }

        TransferStage.RESULT -> {
            val t = created
            ResultScreen(
                transfer = t,
                payeeName = payeeName,
                onDone = { nav.pop() },
            )
        }
    }

    if (showNoteSheet) {
        NoteSheet(
            note = note,
            onNoteChange = { if (it.length <= 60) note = it },
            onCancel = { showNoteSheet = false },
            onConfirm = { showNoteSheet = false },
        )
    }
}


/* ------------------------------------------------------------------ 通用头部 */

@Composable
fun TransferHeader(title: String, subtitle: String? = null, avatarName: String? = null, onBack: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().background(WxColor.pageBg).padding(horizontal = 8.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(36.dp).clip(RoundedCornerShape(18.dp)).clickable(onClick = onBack),
            contentAlignment = Alignment.CenterStart,
        ) {
            androidx.compose.material3.Icon(
                WxIconsV4.Nav.ChevronLeft, contentDescription = "返回",
                tint = WxColor.ink, modifier = Modifier.size(24.dp),
            )
        }
        Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
            Text(title, style = WxType.navTitleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (subtitle != null) {
                Text(subtitle, style = WxType.caption.copy(fontSize = 11.sp, color = WxColor.ink3), maxLines = 1)
            }
        }
        if (avatarName != null) {
            MoneyAvatar(avatarName, size = 38.dp)
            Spacer(Modifier.width(8.dp))
        } else {
            Spacer(Modifier.width(36.dp))
        }
    }
}
