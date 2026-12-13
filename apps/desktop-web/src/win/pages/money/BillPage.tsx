/**
 * 账单流水页（对齐截图 attachment_1797088373_2 设计意图）。
 *
 * - 顶部浅灰胶囊：筛选交易（本地方向筛选）/ 查找交易（memo 过滤）/ 收支统计入口；
 * - 月份标题 + 当月支出/收入汇总（由真实流水整数分聚合，非写死）；
 * - 交易行左侧 40–44dp 圆形浅色底 + 细线彩色图标，中间标题/时间，
 *   右侧金额：支出黑 `-¥`、收入橙 `+¥`；分隔线内缩。
 * - 数据范围诚实标注：游标分页拉取，达到上限时明确"仅最近 N 条，不代表全量"。
 */
import { useEffect, useMemo, useState } from "react";
import {
  Gift,
  ArrowLeftRight,
  ShoppingBag,
  CircleDollarSign,
  Undo2,
  MoreHorizontal,
  Search,
  ChartPie,
  type LucideIcon,
} from "lucide-react";
import {
  createCommerceClient,
  commerceErrorText,
  minorToYuan,
  type CommerceClient,
} from "../../service/commerce";
import { getWinCoreClient } from "../../service/singleton";
import {
  fetchAllStatement,
  aggregateRows,
  type BillRow,
  type FetchScope,
  type BillDirection,
} from "../../service/bill-stats";
import { moneyColors, moneyStyles } from "./money-theme";

export interface BillPageProps {
  client?: CommerceClient;
  onBack?: () => void;
  onOpenStats?: () => void;
}

type Filter = "all" | BillDirection;

const FILTER_LABEL: Record<Filter, string> = { all: "全部", expense: "支出", income: "收入", other: "其他" };

function categoryIcon(category: string, direction: BillDirection): { icon: LucideIcon; color: string; bg: string } {
  if (category === "微信红包") return { icon: Gift, color: "#FA5151", bg: "rgba(250,81,81,0.12)" };
  if (category === "转账") return { icon: ArrowLeftRight, color: moneyColors.switchOn, bg: "rgba(7,193,96,0.12)" };
  if (category === "消费支出") return { icon: ShoppingBag, color: "#3B9BFF", bg: "rgba(59,155,255,0.12)" };
  if (category === "退款") return { icon: Undo2, color: "#3B9BFF", bg: "rgba(59,155,255,0.12)" };
  if (direction === "income") return { icon: CircleDollarSign, color: "#F59E0B", bg: "rgba(245,158,11,0.14)" };
  return { icon: MoreHorizontal, color: moneyColors.ink2, bg: "rgba(125,125,125,0.12)" };
}

export function BillPage({ client: clientProp, onBack, onOpenStats }: BillPageProps) {
  const client = useMemo(() => clientProp ?? createCommerceClient(getWinCoreClient()), [clientProp]);
  const [rows, setRows] = useState<BillRow[]>([]);
  const [scope, setScope] = useState<FetchScope | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");

  useEffect(() => {
    let alive = true;
    setLoading(true);
    fetchAllStatement(client, { maxPages: 20, pageLimit: 100 })
      .then((res) => {
        if (!alive) return;
        setRows(res.rows);
        setScope(res.scope);
      })
      .catch((e) => alive && setError(commerceErrorText(e)))
      .finally(() => alive && setLoading(false));
    return () => {
      alive = false;
    };
  }, [client]);

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return rows.filter((r) => {
      if (filter !== "all" && r.direction !== filter) return false;
      if (q && !r.memo.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [rows, filter, query]);

  // 按月份倒序分组，月汇总由真实行聚合。
  const groups = useMemo(() => {
    const map = new Map<string, BillRow[]>();
    for (const r of visible) {
      const arr = map.get(r.monthKey) ?? [];
      arr.push(r);
      map.set(r.monthKey, arr);
    }
    return [...map.entries()]
      .sort((a, b) => (a[0] < b[0] ? 1 : -1))
      .map(([monthKey, items]) => {
        const stats = aggregateRows(items);
        return { monthKey, items, expense: stats.expenseMinor, income: stats.incomeMinor };
      });
  }, [visible]);

  return (
    <div style={moneyStyles.page} data-testid="bill-page">
      <div style={moneyStyles.navBar}>
        <button type="button" style={moneyStyles.navBtn} onClick={onBack}>‹ 返回</button>
        <span style={moneyStyles.navTitle}>账单</span>
        <button type="button" style={moneyStyles.navBtn} onClick={onOpenStats} data-testid="bill-open-stats">
          <ChartPie size={18} />
        </button>
      </div>

      <div style={{ padding: "10px 12px", background: moneyColors.pageBg, display: "flex", gap: 8, alignItems: "center" }}>
        <button
          type="button"
          onClick={() => setFilter((f) => (f === "all" ? "expense" : f === "expense" ? "income" : f === "income" ? "other" : "all"))}
          data-testid="bill-filter"
          style={{ border: "none", background: moneyColors.field, borderRadius: 16, padding: "7px 14px", fontSize: 13, color: moneyColors.ink, cursor: "pointer" }}
        >
          筛选交易 · {FILTER_LABEL[filter]}
        </button>
        <div style={{ flex: 1, display: "flex", alignItems: "center", gap: 6, background: moneyColors.field, borderRadius: 16, padding: "7px 12px" }}>
          <Search size={15} color={moneyColors.ink3} />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="查找交易"
            data-testid="bill-search"
            style={{ border: "none", outline: "none", background: "transparent", fontSize: 13, flex: 1, color: moneyColors.ink }}
          />
        </div>
        <button type="button" onClick={onOpenStats} style={{ border: "none", background: "transparent", color: moneyColors.ink2, fontSize: 13, cursor: "pointer", whiteSpace: "nowrap" }}>
          收支统计 ›
        </button>
      </div>

      <div style={moneyStyles.body}>
        {scope && (
          <div style={moneyStyles.bannerInfo} data-testid="bill-scope">
            已拉取 {scope.fetched} 条 / {scope.pages} 页（上限 {scope.maxPages} 页 × {scope.pageLimit} 条）。
            {scope.complete ? "已到末页，为当前账户全部流水。" : "达到分页上限，仅为最近一批流水，不代表全量。"}
          </div>
        )}
        {error && <div style={moneyStyles.bannerError} data-testid="bill-error">{error}</div>}
        {loading && <div style={moneyStyles.muted}>加载中…</div>}
        {!loading && groups.length === 0 && !error && (
          <div style={{ ...moneyStyles.card, textAlign: "center", color: moneyColors.ink3, padding: "40px 16px" }} data-testid="bill-empty">
            暂无交易记录
          </div>
        )}

        {groups.map((g) => (
          <div key={g.monthKey} style={{ marginBottom: 10 }}>
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                padding: "10px 14px",
                background: moneyColors.pageBg,
                fontSize: 14,
                color: moneyColors.ink,
              }}
            >
              <span style={{ fontWeight: 600 }}>{g.monthKey.replace("-", "年")}月</span>
              <span style={{ fontSize: 12, color: moneyColors.ink2, fontVariantNumeric: "tabular-nums" }}>
                支出 ¥{minorToYuan(g.expense)}　收入 ¥{minorToYuan(g.income)}
              </span>
            </div>
            <div style={{ background: moneyColors.white }}>
              {g.items.map((r, idx) => {
                const meta = categoryIcon(r.category, r.direction);
                const Icon = meta.icon;
                const income = r.direction === "income";
                return (
                  <div
                    key={r.entryId}
                    data-testid={`bill-row-${r.entryId}`}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      gap: 12,
                      padding: "12px 14px",
                      borderBottom: idx === g.items.length - 1 ? "none" : `1px solid ${moneyColors.hair}`,
                    }}
                  >
                    <div style={{ width: 42, height: 42, borderRadius: 21, background: meta.bg, display: "flex", alignItems: "center", justifyContent: "center", flex: "0 0 auto" }}>
                      <Icon size={22} strokeWidth={1.7} color={meta.color} />
                    </div>
                    <div style={{ flex: 1, minWidth: 0 }}>
                      <div style={{ fontSize: 15, color: moneyColors.ink, whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>{r.memo}</div>
                      <div style={{ fontSize: 12, color: moneyColors.ink3, marginTop: 3 }}>{r.dayLabel} {r.timeLabel}</div>
                    </div>
                    <div
                      style={{
                        fontSize: 16,
                        fontWeight: 600,
                        fontVariantNumeric: "tabular-nums",
                        color: income ? "#F59E0B" : moneyColors.ink,
                      }}
                    >
                      {income ? "+" : "-"}¥{minorToYuan(r.absMinor)}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
