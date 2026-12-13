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

/** 金额键盘输入约束：数字、单个小数点、最多两位小数、整数位上限 10。 */
private fun appendYuanKey(current: String, key: String): String {
    if (key == "back") return current.dropLast(1)
    if (key == ".") {
        if (current.contains(".")) return current
        return if (current.isEmpty()) "0." else "$current."
    }
    if (current.contains(".")) {
        val dec = current.substringAfter(".")
        if (dec.length >= 2) return current
    }
    if (current == "0" && key != ".") return key
    if (current.replace(".", "").length >= 11) return current
    return current + key
}

/**
 * 收款人姓名脱敏（仅展示层，不参与 prepare/create 业务逻辑，也不改后端入参）：
 * 1 字原样；2 字“张*”；≥3 字“张*丰”（首尾保留、中间以 * 替代）。
 * 转账确认页仍展示服务端返回的真实收款人，避免脱敏影响核对。
 */
private fun maskPayeeName(name: String): String {
    val n = name.trim()
    if (n.isEmpty()) return "收款人"
    return when {
        n.length == 1 -> n
        n.length == 2 -> "${n.first()}*"
        else -> "${n.first()}${"*".repeat(n.length - 2)}${n.last()}"
    }
}

/* ------------------------------------------------------------------ 收款人选择 */

@Composable
private fun PayeePicker(
    money: MoneyRepository,
    onPick: (String, String, String) -> Unit,
    onBack: () -> Unit,
) {
    var friends by remember { mutableStateOf<List<MoneyFriend>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var query by remember { mutableStateOf("") }
    var manualId by remember { mutableStateOf("") }
    var manualBusy by remember { mutableStateOf(false) }
    var manualError by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    LaunchedEffect(Unit) {
        runCatching { money.friends() }
            .onSuccess { friends = it }
            .onFailure { }
        loading = false
    }

    val filtered = friends.filter { f ->
        query.isBlank() || f.nickname.contains(query, true) || f.remark.contains(query, true) ||
            f.friendId.contains(query, true)
    }

    WxScreen(bg = WxColor.pageBg) {
        TransferHeader(title = "选择收款人", onBack = onBack)
        Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp)) {
            TextField(
                value = query,
                onValueChange = { query = it },
                placeholder = { Text("搜索昵称 / 备注 / 账号", style = WxType.caption) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(WxColor.white),
                colors = TextFieldDefaults.colors(
                    focusedContainerColor = WxColor.white,
                    unfocusedContainerColor = WxColor.white,
                    focusedIndicatorColor = Color.Transparent,
                    unfocusedIndicatorColor = Color.Transparent,
                ),
            )
            Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                TextField(
                    value = manualId,
                    onValueChange = { manualId = it; manualError = null },
                    placeholder = { Text("输入对方用户 ID / wxid", style = WxType.caption) },
                    singleLine = true,
                    modifier = Modifier.weight(1f).clip(RoundedCornerShape(8.dp)).background(WxColor.white),
                    colors = TextFieldDefaults.colors(
                        focusedContainerColor = WxColor.white,
                        unfocusedContainerColor = WxColor.white,
                        focusedIndicatorColor = Color.Transparent,
                        unfocusedIndicatorColor = Color.Transparent,
                    ),
                )
                Spacer(Modifier.width(8.dp))
                Box(
                    Modifier
                        .clip(RoundedCornerShape(8.dp))
                        .background(if (!manualBusy && manualId.isNotBlank()) WxColor.switchOn else WxColor.switchOn.copy(alpha = 0.45f))
                        .clickable(enabled = !manualBusy && manualId.isNotBlank()) {
                            val id = manualId.trim()
                            manualBusy = true
                            manualError = null
                            scope.launch {
                                try {
                                    val p = money.profile(id)
                                    onPick(p.userId, p.name.ifBlank { p.userId }, "")
                                } catch (e: Throwable) {
                                    manualError = MoneyFormat.commerceErrorText(e)
                                } finally {
                                    manualBusy = false
                                }
                            }
                        }
                        .padding(horizontal = 14.dp, vertical = 12.dp),
                ) {
                    if (manualBusy) CircularProgressIndicator(Modifier.size(16.dp), color = Color.White, strokeWidth = 2.dp)
                    else Text("查询", color = Color.White, fontSize = 14.sp)
                }
            }
            manualError?.let { MoneyErrorBanner(it) }
        }
        if (loading) {
            Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) {
                CircularProgressIndicator(modifier = Modifier.size(24.dp), color = WxColor.green)
            }
        } else if (filtered.isEmpty()) {
            WxEmpty(title = "没有匹配的联系人", desc = "可在上方输入对方用户 ID 直接查询。")
        } else {
            LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
                items(filtered, key = { it.friendId }) { f ->
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .background(WxColor.white)
                            .clickable { onPick(f.friendId, f.nickname.ifBlank { f.friendId }, f.remark) }
                            .padding(horizontal = 14.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        MoneyAvatar(f.nickname.ifBlank { f.friendId }, size = 40.dp)
                        Spacer(Modifier.width(12.dp))
                        Column(Modifier.weight(1f)) {
                            Text(
                                f.remark.ifBlank { f.nickname.ifBlank { f.friendId } },
                                style = WxType.rowTitleSm,
                                maxLines = 1, overflow = TextOverflow.Ellipsis,
                            )
                            Text("号：${f.friendId}", style = WxType.caption, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
        }
    }
}

/* ------------------------------------------------------------------ 金额输入（截图 0/1） */

@Composable
private fun EntryScreen(
    payeeName: String,
    payeeRemark: String,
    payeeWxid: String,
    payeeId: String,
    myId: String,
    yuanInput: String,
    note: String,
    balance: MoneyWalletBalance?,
    preparing: Boolean,
    error: String?,
    onBack: () -> Unit,
    onKey: (String) -> Unit,
    onOpenNote: () -> Unit,
    onTransfer: () -> Unit,
) {
    val cents = MoneyAmounts.yuanInputToCents(yuanInput)
    val amountValid = MoneyAmounts.isPositiveCents(cents) && payeeId != myId
    val displayParts = MoneyAmounts.centsToYuanParts(cents)
    val isSelf = payeeId.isNotBlank() && payeeId == myId

    WxScreen(bg = WxColor.pageBg) {
        TransferHeader(
            title = "转账给 ${maskPayeeName(payeeName)}${if (payeeRemark.isNotBlank()) "（*${payeeRemark}）" else ""}",
            subtitle = "号：${payeeWxid.ifBlank { payeeId }}",
            avatarName = payeeName.ifBlank { payeeId },
            onBack = onBack,
        )
        Column(Modifier.weight(1f).fillMaxWidth()) {
            // 金额白卡（截图 0）。
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = 10.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(WxColor.white)
                    .padding(horizontal = 18.dp, vertical = 16.dp),
            ) {
                Text("转账金额", style = WxType.caption.copy(fontSize = 13.sp, color = WxColor.ink2))
                Row(
                    Modifier.fillMaxWidth().padding(top = 10.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.Bottom,
                ) {
                    Text("¥", fontSize = 26.sp, fontWeight = FontWeight.Medium, color = WxColor.ink)
                    Spacer(Modifier.width(6.dp))
                    Text(
                        displayParts.first,
                        fontSize = 40.sp, fontWeight = FontWeight.Medium, color = WxColor.ink,
                    )
                    Text(
                        ".${displayParts.second}",
                        fontSize = 24.sp, fontWeight = FontWeight.Medium, color = WxColor.ink,
                        modifier = Modifier.padding(bottom = 4.dp),
                    )
                    // 绿色光标（截图 0）。
                    Box(
                        Modifier
                            .padding(start = 3.dp, bottom = 6.dp)
                            .width(2.dp)
                            .height(34.dp)
                            .background(WxColor.switchOn),
                    )
                }
                Box(Modifier.fillMaxWidth().height(1.dp).background(WxColor.hair))
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clickable(onClick = onOpenNote)
                        .padding(vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        note.ifBlank { "添加转账说明" },
                        style = WxType.body.copy(
                            fontSize = 15.sp,
                            color = if (note.isBlank()) WxColor.blueGray else WxColor.ink,
                        ),
                        maxLines = 1, overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Text("›", fontSize = 20.sp, color = WxColor.chevron)
                }
            }

            // 真实余额（服务端账本，非假余额）。
            if (balance != null) {
                Text(
                    "可用余额 ¥${MoneyAmounts.centsToYuan(balance.availableCents)}（冻结 ¥${MoneyAmounts.centsToYuan(balance.lockedCents)}）",
                    style = WxType.caption.copy(fontSize = 12.sp, color = WxColor.ink3),
                    modifier = Modifier.padding(start = 18.dp, end = 18.dp, top = 2.dp),
                )
            }

            if (isSelf) {
                MoneyErrorBanner("不能给自己转账：请选择其他收款人。")
            }
            error?.let { MoneyErrorBanner(it) }
            if (error?.contains("余额不足") == true) {
                MoneyBlockedNotice(
                    title = "充值未接入",
                    reason = "外部支付渠道（微信/银行卡）尚未接入（BLOCKED），当前仅能使用服务端沙箱账本余额；请联系管理员注资后重试。",
                )
            }
        }

        // 数字键盘（截图 1），绿色“转账”键。
        MoneyKeypad(
            onKey = onKey,
            actionLabel = if (preparing) "提交中" else "转账",
            onAction = onTransfer,
            actionEnabled = amountValid && !preparing && !isSelf,
            actionLoading = preparing,
        )
    }
}

/* ------------------------------------------------------------------ 转账说明弹层（截图 2） */

@Composable
private fun NoteSheet(note: String, onNoteChange: (String) -> Unit, onCancel: () -> Unit, onConfirm: () -> Unit) {
    MoneyBottomSheet(onDismiss = onCancel) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp)) {
            Text("转账说明", style = WxType.navTitleSmall, modifier = Modifier.align(Alignment.CenterHorizontally))
            Spacer(Modifier.height(14.dp))
            TextField(
                value = note,
                onValueChange = onNoteChange,
                placeholder = { Text("收付款双方可见，最多60个字。", style = WxType.body.copy(color = WxColor.ink3)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(WxColor.field),
                colors = TextFieldDefaults.colors(
                    focusedContainerColor = WxColor.field,
                    unfocusedContainerColor = WxColor.field,
                    focusedIndicatorColor = Color.Transparent,
                    unfocusedIndicatorColor = Color.Transparent,
                ),
            )
            Row(Modifier.fillMaxWidth().padding(top = 6.dp), horizontalArrangement = Arrangement.End) {
                Text("${note.length}/60", style = WxType.caption.copy(color = WxColor.ink3))
            }
            Spacer(Modifier.height(10.dp))
            Row(Modifier.fillMaxWidth()) {
                Box(
                    Modifier
                        .weight(1f)
                        .height(44.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(WxColor.field)
                        .clickable(onClick = onCancel),
                    contentAlignment = Alignment.Center,
                ) { Text("取消", style = WxType.button.copy(color = WxColor.ink)) }
                Spacer(Modifier.width(12.dp))
                Box(
                    Modifier
                        .weight(1f)
                        .height(44.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(if (note.length <= 60) WxColor.switchOn else WxColor.switchOn.copy(alpha = 0.4f))
                        .clickable(enabled = note.length <= 60, onClick = onConfirm),
                    contentAlignment = Alignment.Center,
                ) { Text("确定", style = WxType.button) }
            }
            Spacer(Modifier.height(10.dp))
        }
    }
}

/* ------------------------------------------------------------------ 确认页（prepare 后） */

@Composable
private fun ConfirmScreen(
    draft: MoneyTransferDraft,
    payeeName: String,
    payeeRemark: String,
    payeeWxid: String,
    creating: Boolean,
    error: String?,
    onBack: () -> Unit,
    onConfirm: () -> Unit,
) {
    WxScreen(bg = WxColor.pageBg) {
        TransferHeader(title = "确认转账", onBack = onBack)
        Column(Modifier.weight(1f).fillMaxWidth().padding(16.dp)) {
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(WxColor.white).padding(20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                MoneyAvatar(payeeName.ifBlank { draft.payeeId }, size = 56.dp)
                Spacer(Modifier.height(10.dp))
                Text(
                    "${payeeName.ifBlank { draft.payeeId }}${if (payeeRemark.isNotBlank()) "(*$payeeRemark)" else ""}",
                    style = WxType.rowTitle,
                )
                Text("号：${payeeWxid.ifBlank { draft.payeeId }}", style = WxType.caption, modifier = Modifier.padding(top = 2.dp))
                Spacer(Modifier.height(16.dp))
                Text("¥${MoneyAmounts.centsToYuan(draft.amountCents)}", fontSize = 34.sp, fontWeight = FontWeight.Medium, color = WxColor.ink)
                if (draft.memo.isNotBlank()) {
                    Text("说明：${draft.memo}", style = WxType.caption.copy(color = WxColor.ink2), modifier = Modifier.padding(top = 8.dp))
                }
                Text(
                    "收款人：${draft.payeeId}",
                    style = WxType.caption.copy(color = WxColor.ink3),
                    modifier = Modifier.padding(top = 6.dp),
                )
            }
            error?.let { MoneyErrorBanner(it) }
            Spacer(Modifier.weight(1f))
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(48.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(if (!creating) WxColor.switchOn else WxColor.switchOn.copy(alpha = 0.5f))
                    .clickable(enabled = !creating, onClick = onConfirm),
                contentAlignment = Alignment.Center,
            ) {
                if (creating) CircularProgressIndicator(Modifier.size(22.dp), color = Color.White, strokeWidth = 2.dp)
                else Text("确认转账", style = WxType.button)
            }
            Spacer(Modifier.height(12.dp))
            Text(
                "确认后资金将被冻结，等待对方收款；24 小时未领取将按服务端规则退回。",
                style = WxType.caption.copy(color = WxColor.ink3, lineHeight = 16.sp),
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

/* ------------------------------------------------------------------ 结果页 */

@Composable
private fun ResultScreen(transfer: MoneyTransfer?, payeeName: String, onDone: () -> Unit) {
    WxScreen(bg = WxColor.pageBg) {
        TransferHeader(title = "转账结果", onBack = onDone)
        Column(Modifier.weight(1f).fillMaxWidth().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Spacer(Modifier.height(24.dp))
            Box(
                Modifier.size(64.dp).clip(RoundedCornerShape(32.dp)).background(WxColor.switchOn),
                contentAlignment = Alignment.Center,
            ) { Text("✓", color = Color.White, fontSize = 34.sp, fontWeight = FontWeight.Bold) }
            Spacer(Modifier.height(16.dp))
            Text("转账已发起", style = WxType.navTitle)
            Spacer(Modifier.height(8.dp))
            Text(
                "已发送给 ${payeeName.ifBlank { transfer?.payeeId.orEmpty() }}，等待对方确认收款。",
                style = WxType.body.copy(color = WxColor.ink2),
            )
            if (transfer != null) {
                Spacer(Modifier.height(16.dp))
                Column(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(WxColor.white).padding(16.dp),
                ) {
                    ResultRow("转账单号", transfer.transferId)
                    ResultRow("金额", "¥${MoneyAmounts.centsToYuan(transfer.amountCents)}")
                    ResultRow("状态", transfer.status)
                    ResultRow("说明", transfer.memo.ifBlank { "—" })
                }
            }
            Spacer(Modifier.weight(1f))
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(48.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(WxColor.switchOn)
                    .clickable(onClick = onDone),
                contentAlignment = Alignment.Center,
            ) { Text("完成", style = WxType.button) }
        }
    }
}

@Composable
private fun ResultRow(label: String, value: String) {
    Row(Modifier.fillMaxWidth().padding(vertical = 6.dp)) {
        Text(label, style = WxType.caption.copy(color = WxColor.ink3), modifier = Modifier.width(72.dp))
        Text(value, style = WxType.body.copy(fontSize = 14.sp), modifier = Modifier.weight(1f))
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
