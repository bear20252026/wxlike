/**
 * 账单 / 收支统计客户端聚合（Windows 对齐「账单 / 月账单 / 年账单」视觉基准）。
 *
 * 数据来源与口径（硬约束）：
 * 1. 唯一真实数据源是 `walletStatement`（后端 `statement.page`）。金额 `amount.minor`
 *    为**带符号整数分**：ledger 分录正=贷记（钱包收入）、负=借记（钱包支出），
 *    `Money::from_minor` 保留符号，http 原样输出字符串。因此方向可由符号真实判定。
 * 2. 服务端当前**没有**交易类型/分类字段（statement 只回 entry_id/journal_id/amount/
 *    memo/created_at）。分类（消费/红包/转账/其他）只能按 memo 文本做**启发式**归类，
 *    未命中一律归「其他」，不臆造类型；该缺口在报告中列为 PARTIAL，并给出服务端
 *    聚合接口契约作为下一步。
 * 3. 所有合计/笔数/占比/柱高均用 BigInt 整数分计算，展示时才格式化为元；
 *    禁止浮点累加。合计为 0 时占比/柱高返回 0，不做除零。
 * 4. statement.page 是游标分页；客户端可循环拉取，但必须标注数据范围
 *    （拉了几页、多少条、是否到末页、是否被上限截断），不得拿一页冒充全月/全年。
 * 5. 月份/年份、分类、最大柱值全部动态取自真实行；无数据返回空态/0，不放假柱假占比。
 */
import type { CommerceClient, StatementEntry } from "./commerce";

export type BillDirection = "expense" | "income" | "other";

export interface BillRow {
  entryId: string;
  /** 带符号分（负支出 / 正收入），字符串。 */
  signedMinor: string;
  /** 绝对值分（展示用）。 */
  absMinor: string;
  memo: string;
  createdAt: string;
  direction: BillDirection;
  /** memo 启发式分类；服务端无 type 字段，未知归「其他」。 */
  category: string;
  monthKey: string; // YYYY-MM（本地时区）
  yearKey: string; // YYYY
  dayLabel: string; // M月D日
  timeLabel: string; // HH:MM
}

export interface MonthSummary {
  monthKey: string;
  label: string;
  expenseMinor: string;
  incomeMinor: string;
  count: number;
}

export interface CategorySum {
  category: string;
  minor: string;
  /** 占同方向合计的基点（0..10000），仅用于条宽；合计 0 时为 0。 */
  ratioBp: number;
}

export interface PeriodStats {
  expenseMinor: string;
  incomeMinor: string;
  count: number;
  /** 支出或收入方向的分类构成（按金额降序）。 */
  categories: CategorySum[];
  /** 按月聚合（升序），柱图/月汇总共用。 */
  monthly: MonthSummary[];
  /** 同方向最大单笔/月合计，用于柱图缩放；全 0 时为 "0"。 */
  maxExpenseMinor: string;
  maxIncomeMinor: string;
}

export interface FetchScope {
  pages: number;
  fetched: number;
  /** 是否拉到 has_more=false（完整）；被 maxPages 截断时为 false。 */
  complete: boolean;
  capped: boolean;
  maxPages: number;
  pageLimit: number;
}

export interface FetchedStatement {
  rows: BillRow[];
  scope: FetchScope;
}

/* ---------------- 时间 ---------------- */

/** 把服务端 created_at（epoch 毫秒/秒，或 ISO 字符串）解析为毫秒时间戳。 */
export function parseEpochMs(createdAt: string | number): number {
  if (typeof createdAt === "number") {
    return createdAt < 1e12 ? createdAt * 1000 : createdAt;
  }
  const s = String(createdAt).trim();
  if (/^\d+$/.test(s)) {
    const n = Number(s);
    return s.length <= 10 ? n * 1000 : n;
  }
  const t = Date.parse(s);
  return Number.isFinite(t) ? t : 0;
}

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

export function monthKeyOf(ms: number): string {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}`;
}

export function yearKeyOf(ms: number): string {
  return String(new Date(ms).getFullYear());
}

export function monthLabel(monthKey: string): string {
  const [y, m] = monthKey.split("-");
  return `${y}年${Number(m)}月`;
}

/* ---------------- 方向 / 分类 ---------------- */

/** 方向由带符号金额判定（真实字段）；0 归 other。 */
export function classifyDirection(signedMinor: string): BillDirection {
  try {
    const n = BigInt(signedMinor);
    if (n < 0n) return "expense";
    if (n > 0n) return "income";
  } catch {
    /* 非法金额按 other，不抛 */
  }
  return "other";
}

/**
 * 分类启发式（PARTIAL：服务端未返回 type）。
 * 仅依据真实 memo 文本关键词；未命中归「其他」，绝不臆造。
 */
export function classifyCategory(memo: string, direction: BillDirection): string {
  const m = memo || "";
  if (/红包|redpacket/i.test(m)) return "微信红包";
  if (/转账|transfer/i.test(m)) return "转账";
  if (/充值|零钱通|理财|基金|保险|还款|信用卡/.test(m)) return "金融理财";
  if (/退款|退回|refund/i.test(m)) return "退款";
  if (direction === "income") {
    if (/收款|入账|收入|红包/.test(m)) return "收款";
    return "其他";
  }
  if (/消费|付款|扫码|商户|订单|购物|餐饮|交通|打车|缴费/.test(m)) return "消费支出";
  return "其他";
}

export function toBillRow(entry: StatementEntry): BillRow {
  const signed = entry.amount.minor || "0";
  const direction = classifyDirection(signed);
  const abs = signed.startsWith("-") ? signed.slice(1) : signed;
  const ms = parseEpochMs(entry.createdAt);
  const d = new Date(ms);
  return {
    entryId: entry.entryId,
    signedMinor: signed,
    absMinor: abs,
    memo: entry.memo || "资金变动",
    createdAt: entry.createdAt,
    direction,
    category: classifyCategory(entry.memo, direction),
    monthKey: monthKeyOf(ms),
    yearKey: yearKeyOf(ms),
    dayLabel: ms ? `${d.getMonth() + 1}月${d.getDate()}日` : "",
    timeLabel: ms ? `${pad2(d.getHours())}:${pad2(d.getMinutes())}` : "",
  };
}

/* ---------------- 聚合（BigInt，无浮点累加） ---------------- */

function sumMinor(rows: BillRow[], pick: (r: BillRow) => string): bigint {
  let total = 0n;
  for (const r of rows) {
    try {
      total += BigInt(pick(r));
    } catch {
      /* 跳过非法行 */
    }
  }
  return total;
}

/** 分类占比基点（0..10000）；合计 0 返回 0，不除零。 */
export function ratioBp(partMinor: string, totalMinor: string): number {
  try {
    const p = BigInt(partMinor);
    const t = BigInt(totalMinor);
    if (t <= 0n) return 0;
    return Number((p * 10000n) / t);
  } catch {
    return 0;
  }
}

/** 柱高百分比（0..100），按最大值缩放；max=0 返回 0，不画假高度。 */
export function barWidthPct(valueMinor: string, maxMinor: string): number {
  try {
    const v = BigInt(valueMinor);
    const m = BigInt(maxMinor);
    if (m <= 0n || v <= 0n) return 0;
    return Number((v * 100n) / m);
  } catch {
    return 0;
  }
}

export interface AggregateFilter {
  direction?: BillDirection | "all";
  monthKey?: string;
  yearKey?: string;
}

/**
 * 聚合账单行。direction 过滤支出/收入/其他；monthKey/yearKey 限定期间。
 * 分类构成按所选方向合计；monthly 始终按支出/收入分别汇总（供月对比）。
 */
export function aggregateRows(rows: BillRow[], filter: AggregateFilter = {}): PeriodStats {
  const inPeriod = rows.filter((r) => {
    if (filter.monthKey && r.monthKey !== filter.monthKey) return false;
    if (filter.yearKey && r.yearKey !== filter.yearKey) return false;
    return true;
  });

  const expenseRows = inPeriod.filter((r) => r.direction === "expense");
  const incomeRows = inPeriod.filter((r) => r.direction === "income");
  const expenseMinor = sumMinor(expenseRows, (r) => r.absMinor);
  const incomeMinor = sumMinor(incomeRows, (r) => r.absMinor);

  const direction = filter.direction ?? "all";
  const scoped =
    direction === "all" ? inPeriod : inPeriod.filter((r) => r.direction === direction);
  const scopedTotal =
    direction === "income" ? incomeMinor : direction === "expense" ? expenseMinor : expenseMinor + incomeMinor;

  // 分类构成（按所选方向；all 时按绝对值合并支出+收入）。
  const catMap = new Map<string, bigint>();
  for (const r of scoped) {
    const cur = catMap.get(r.category) ?? 0n;
    catMap.set(r.category, cur + BigInt(r.absMinor || "0"));
  }
  const categories: CategorySum[] = [...catMap.entries()]
    .map(([category, minor]) => ({
      category,
      minor: minor.toString(),
      ratioBp: ratioBp(minor.toString(), scopedTotal.toString()),
    }))
    .sort((a, b) => (BigInt(b.minor) > BigInt(a.minor) ? 1 : -1));

  // 按月汇总（升序）。
  const monthMap = new Map<string, MonthSummary>();
  for (const r of inPeriod) {
    const cur = monthMap.get(r.monthKey) ?? {
      monthKey: r.monthKey,
      label: monthLabel(r.monthKey),
      expenseMinor: "0",
      incomeMinor: "0",
      count: 0,
    };
    cur.count += 1;
    if (r.direction === "expense") cur.expenseMinor = (BigInt(cur.expenseMinor) + BigInt(r.absMinor)).toString();
    if (r.direction === "income") cur.incomeMinor = (BigInt(cur.incomeMinor) + BigInt(r.absMinor)).toString();
    monthMap.set(r.monthKey, cur);
  }
  const monthly = [...monthMap.values()].sort((a, b) => (a.monthKey < b.monthKey ? -1 : 1));

  const maxExpense = monthly.reduce((m, x) => (BigInt(x.expenseMinor) > m ? BigInt(x.expenseMinor) : m), 0n);
  const maxIncome = monthly.reduce((m, x) => (BigInt(x.incomeMinor) > m ? BigInt(x.incomeMinor) : m), 0n);

  return {
    expenseMinor: expenseMinor.toString(),
    incomeMinor: incomeMinor.toString(),
    count: scoped.length,
    categories,
    monthly,
    maxExpenseMinor: maxExpense.toString(),
    maxIncomeMinor: maxIncome.toString(),
  };
}

/** 近 N 个月（按真实出现的月份，取最后 N 个；不足不补假月）。 */
export function lastNMonths(monthly: MonthSummary[], n: number): MonthSummary[] {
  return monthly.slice(Math.max(0, monthly.length - n));
}

/* ---------------- 分页拉取（标注范围） ---------------- */

/**
 * 循环拉取 statement.page 直到末页或达到 maxPages 上限。
 * 注意：服务端游标是 JSON number，客户端以 string 持有 next_cursor，请求时转 number。
 */
export async function fetchAllStatement(
  client: CommerceClient,
  options: { maxPages?: number; pageLimit?: number; currency?: string } = {},
): Promise<FetchedStatement> {
  const maxPages = options.maxPages ?? 20;
  const pageLimit = options.pageLimit ?? 100;
  const currency = options.currency ?? "CNY";
  const rows: BillRow[] = [];
  let cursor: string | null = null;
  let pages = 0;

  for (let page = 0; page < maxPages; page += 1) {
    const data = await client.walletStatement(cursor, pageLimit, currency);
    pages += 1;
    for (const e of data.items) rows.push(toBillRow(e));
    if (!data.hasMore || !data.nextCursor) {
      return {
        rows,
        scope: { pages, fetched: rows.length, complete: true, capped: false, maxPages, pageLimit },
      };
    }
    cursor = data.nextCursor;
  }
  return {
    rows,
    scope: { pages, fetched: rows.length, complete: false, capped: true, maxPages, pageLimit },
  };
}
