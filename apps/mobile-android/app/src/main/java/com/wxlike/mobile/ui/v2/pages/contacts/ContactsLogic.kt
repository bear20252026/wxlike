package com.wxlike.mobile.ui.v2.pages.contacts

import com.wxlike.mobile.data.model.ContactFriend
import com.wxlike.mobile.data.model.ContactFriendRequest
import com.wxlike.mobile.data.model.ContactGroupConversation

/**
 * 通讯录线纯 Kotlin 逻辑（架构边界：不依赖 android.* / compose / uniffi，可用 kotlinc + JUnit4 直接跑）。
 *
 * 覆盖：首字母分组与 A-Z 索引、群判定与过滤、好友申请状态映射与近三天/三天前分组、
 * 本地搜索过滤、WxLike 号脱敏、标签汇总、性别图标映射。
 * 所有输入均为 data 层 UiModel，UI 不直接接触 FFI。
 */

/** 一个首字母分组（A-Z 或 #）。 */
data class IndexGroup<T>(val initial: String, val items: List<T>)

/** 「新的朋友」时间带分组：近三天 / 三天前。 */
data class RequestTimeGroup(val band: String, val items: List<ContactFriendRequest>)

/** 标签组（真实来自 ContactFriend.tags 投影；无标签写接口）。 */
data class TagGroup(val tag: String, val count: Int, val names: List<String>)

/** 通讯录标签页汇总：未设置标签的朋友 + 各标签组。 */
data class TagSummary(
    val untaggedCount: Int,
    val untaggedNames: List<String>,
    val groups: List<TagGroup>,
)

/** 性别标记（用于资料页性别图标；缺字段返回 UNKNOWN，不臆造）。 */
enum class GenderMark { MALE, FEMALE, UNKNOWN }

/** 仅聊天好友：当前 FFI 无 only_chat/朋友权限投影，诚实缺失说明。 */
const val ONLY_CHAT_UNAVAILABLE_REASON =
    "当前核心没有「仅聊天」好友投影：FfiFriend 无 only_chat/权限字段，friend.permission.* 写接口未接入。" +
        "因此不伪造朋友数量，底部「添加/移出」保持禁用。"

/** 公众号/服务号：无 official 通道。 */
const val OFFICIAL_UNAVAILABLE_REASON =
    "FFI 无 official/account/article.* 方法，服务端无公众号/服务号路由，也无图文媒体平面；" +
        "不复制截图中的示例公众号，列表为空。"

/** 企业联系人：无 enterprise 通道。 */
const val ENTERPRISE_UNAVAILABLE_REASON =
    "FFI 无 enterprise/contact.* 方法，服务端无企业联系人路由；不硬编码截图中的公司名与姓名。"

/** 标签写操作缺失（只读 friends().tags 投影）。 */
const val TAG_WRITE_UNAVAILABLE_REASON =
    "标签新建/编辑写接口未接入（无 tag.create/update FFI）；当前仅只读展示 friends() 自带的标签投影。"

private val CJK_INITIALS: Map<Char, Char> = buildMap {
    val pairs = "阿A 安A 白B 包B 鲍B 毕B 边B 卞B 蔡C 曹C 岑C 常C 陈C 成C 程C 迟C 储C 崔C 戴D 邓D 丁D 董D 杜D 段D 樊F 范F 方F 房F 费F 冯F 傅F 高G 葛G 龚G 宫G 古G 顾G 关G 郭G 韩H 何H 贺H 洪H 侯H 胡H 黄H 霍H 纪J 吉J 贾J 简J 江J 姜J 蒋J 金J 靳J 康K 柯K 孔K 赖L 蓝L 劳L 雷L 冷L 黎L 李L 连L 梁L 廖L 林L 刘L 柳L 龙L 卢L 鲁L 陆L 吕L 罗L 骆L 马M 毛M 梅M 孟M 苗M 闵M 莫M 穆M 倪N 聂N 牛N 欧O 潘P 庞P 裴P 彭P 蒲P 戚Q 齐Q 钱Q 强Q 秦Q 邱Q 任R 沈S 盛S 施S 石S 史S 宋S 苏S 孙S 谭T 汤T 唐T 陶T 田T 童T 涂T 万W 汪W 王W 韦W 魏W 温W 文W 翁W 吴W 伍W 武W 夏X 萧X 肖X 谢X 辛X 邢X 徐X 许X 薛X 严Y 颜Y 杨Y 姚Y 叶Y 殷Y 尹Y 应Y 于Y 余Y 俞Y 袁Y 岳Y 曾Z 张Z 章Z 赵Z 郑Z 钟Z 周Z 朱Z 诸Z 祝Z 庄Z 邹Z 左Z"
    pairs.split(' ').forEach { token ->
        if (token.length >= 2) put(token[0], token[1])
    }
}

/**
 * 取展示名首字母（大写 A-Z）。
 * - ASCII 字母直接大写；数字/符号归 `#`；
 * - 常见汉字按内置姓氏/常用字表映射（本地最佳努力，非完整拼音库），未命中归 `#`；
 * - 空串归 `#`。
 */
fun nameInitial(name: String): String {
    val first = name.trim().firstOrNull() ?: return "#"
    return when {
        first in 'A'..'Z' -> first.toString()
        first in 'a'..'z' -> first.uppercase()
        first in '0'..'9' -> "#"
        first.code in 0x4E00..0x9FFF -> CJK_INITIALS[first]?.toString() ?: "#"
        else -> "#"
    }
}

/** 按首字母分组并按 A-Z、# 排序；组内按名称小写排序。 */
fun <T> groupByInitial(items: List<T>, nameOf: (T) -> String): List<IndexGroup<T>> {
    val byInitial = items.groupBy { nameInitial(nameOf(it)) }
    val order = ('A'..'Z').map { it.toString() } + "#"
    return order.mapNotNull { key ->
        byInitial[key]?.let { group ->
            IndexGroup(key, group.sortedBy { nameOf(it).lowercase() })
        }
    }
}

/** 右侧 A-Z 索引字母（仅含有数据的分组）。 */
fun indexLetters(groups: List<IndexGroup<*>>): List<String> = groups.map { it.initial }

/** 群判定：kind 含 group（忽略大小写）或成员数 > 2（与 ChatsPage.toChatItem 口径一致）。 */
fun isGroupConversation(kind: String, members: Long): Boolean =
    kind.contains("group", ignoreCase = true) || members > 2

/**
 * 从会话列表过滤真实群聊。群聊页（截图 04）不做 A-Z 分组，保持 conversations() 返回的真实顺序，
 * 不按群名 Unicode/拼音重排，避免伪造排序。
 */
fun filterGroupConversations(rows: List<ContactGroupConversation>): List<ContactGroupConversation> =
    rows.filter { isGroupConversation(it.kind, it.members) }

/** 好友申请状态 → 右侧中文文案；未知状态原样透出，不伪造「已过期」。 */
fun requestStatusLabel(status: String, incoming: Boolean): String = when (status.lowercase()) {
    "accepted" -> "已添加"
    "expired" -> "已过期"
    "declined" -> "已拒绝"
    "pending" -> if (incoming) "待验证" else "等待通过"
    else -> status.ifBlank { "未知状态" }
}

/** 收到的待处理申请才显示「接受/拒绝」操作；已处理/发出的申请只展示状态。 */
fun isPendingIncoming(req: ContactFriendRequest): Boolean =
    req.incoming && req.status.equals("pending", ignoreCase = true)

/**
 * 按「近三天 / 三天前」分组。
 * 时间窗 [windowMs] 默认 3 天；createdAtMs=0（旧服务端缺省）保守归入「三天前」。
 * 每组内按时间倒序。
 */
fun groupRequestsByRecency(
    requests: List<ContactFriendRequest>,
    nowMs: Long,
    windowMs: Long = 3L * 24 * 60 * 60 * 1000,
): List<RequestTimeGroup> {
    fun isRecent(r: ContactFriendRequest): Boolean =
        r.createdAtMs > 0L && nowMs - r.createdAtMs <= windowMs
    val recent = requests.filter { isRecent(it) }.sortedByDescending { it.createdAtMs }
    val older = requests.filterNot { isRecent(it) }.sortedByDescending { it.createdAtMs }
    return buildList {
        if (recent.isNotEmpty()) add(RequestTimeGroup("近三天", recent))
        if (older.isNotEmpty()) add(RequestTimeGroup("三天前", older))
    }
}

/** 新的朋友本地搜索：匹配展示名/对方 id/验证消息/状态；空 query 返回全部。 */
fun filterRequests(requests: List<ContactFriendRequest>, query: String): List<ContactFriendRequest> {
    val q = query.trim().lowercase()
    if (q.isEmpty()) return requests
    return requests.filter { r ->
        r.displayName.lowercase().contains(q) ||
            r.counterpartId.lowercase().contains(q) ||
            r.message.lowercase().contains(q) ||
            r.status.lowercase().contains(q)
    }
}

/** 通讯录好友本地搜索：匹配展示名/备注/昵称/id/签名。 */
fun filterFriends(friends: List<ContactFriend>, query: String): List<ContactFriend> {
    val q = query.trim().lowercase()
    if (q.isEmpty()) return friends
    return friends.filter { f ->
        f.displayName.lowercase().contains(q) ||
            f.remark.lowercase().contains(q) ||
            f.nickname.lowercase().contains(q) ||
            f.friendId.lowercase().contains(q) ||
            f.signature.lowercase().contains(q)
    }
}

/**
 * 中间脱敏：保留头 [head] 位与尾 [tail] 位，中间以 * 替代。
 * 长度不足时保留头部、其余掩码，绝不原样返回完整敏感串。
 */
fun maskMiddle(value: String, head: Int = 2, tail: Int = 2): String {
    if (value.isEmpty()) return ""
    if (value.length <= head + tail) {
        return value.mapIndexed { i, c -> if (i < head) c else '*' }.joinToString("")
    }
    val keepHead = value.take(head)
    val keepTail = value.takeLast(tail)
    val maskLen = (value.length - head - tail).coerceAtLeast(1)
    return keepHead + "*".repeat(maskLen) + keepTail
}

/** 性别字段 → 图标标记；无法识别返回 UNKNOWN（不臆造性别图标）。 */
fun genderMark(gender: String): GenderMark = when (gender.trim().lowercase()) {
    "male", "m", "1", "男" -> GenderMark.MALE
    "female", "f", "2", "女" -> GenderMark.FEMALE
    else -> GenderMark.UNKNOWN
}

/**
 * 通讯录标签汇总（真实只读投影）：
 * - 未设置标签的朋友：tags 为空的好友数 + 姓名摘要；
 * - 标签组：把每个好友的 tags 展平计数，按数量降序、标签名升序，组内姓名去重。
 * 标签写接口缺失由 UI 层在「新建/编辑」处说明，本函数不伪造 q/36 等截图示例。
 */
fun buildTagSummary(friends: List<ContactFriend>, nameLimit: Int = 8): TagSummary {
    val untagged = friends.filter { it.tags.isEmpty() }
    val untaggedNames = untagged.map { it.displayName }.take(nameLimit)

    data class TagAcc(val tag: String, val names: MutableList<String>)
    val acc = LinkedHashMap<String, TagAcc>()
    friends.forEach { f ->
        f.tags.distinct().forEach { tag ->
            val bucket = acc.getOrPut(tag) { TagAcc(tag, mutableListOf()) }
            if (bucket.names.none { it == f.displayName }) bucket.names.add(f.displayName)
        }
    }
    val groups = acc.values.map { a ->
        TagGroup(a.tag, a.names.size, a.names.take(nameLimit))
    }.sortedWith(compareByDescending<TagGroup> { it.count }.thenBy { it.tag })

    return TagSummary(
        untaggedCount = untagged.size,
        untaggedNames = untaggedNames,
        groups = groups,
    )
}

/** 标签姓名摘要：逗号拼接，超出 [nameLimit] 加省略号（对齐截图「A, B, C…」）。 */
fun summarizeNames(names: List<String>, total: Int): String {
    if (names.isEmpty()) return ""
    val joined = names.joinToString("，")
    return if (total > names.size) "$joined…" else joined
}
