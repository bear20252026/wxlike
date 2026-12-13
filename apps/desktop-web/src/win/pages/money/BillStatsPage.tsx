/**
 * 收支统计页（对齐截图 attachment_1797088439_0 / _1 设计意图）。
 *
 * 顶部绿色头图：月账单/年账单切换、期间选择、支出/收入/其他分段、"共 N 笔，合计 ¥X"。
 * 白色内容区：月账单近 6 个月对比柱图（当前期间深绿、其余浅绿，柱顶金额/柱底月份）；
 * 分类构成：细线彩色图标 + 分类名 + 横向占比条 + 金额。
 *
 * 硬约束：周期/笔数/合计/分类/占比/柱高全部由真实流水整数分聚合；无数据空态/0，
 * 不写死示例值；合计 0 不除零；期间/方向/年月切换都基于已拉取真实行重算；
 * 数据范围（页数/条数/是否完整）显式标注，不拿一页冒充全量。
 */
import { useEffect, useMemo, useState } from "react";
import { Gift, ArrowLeftRight, ShoppingBag, CircleDollarSign, Undo2, MoreHorizontal, type LucideIcon } from "lucide-react";
import { createCommerceClient, commerceErrorText, minorToYuan, type CommerceClient } from "../../service/commerce";
import { getWinCoreClient } from "../../service/singleton";
import {
  fetchAllStatement,
  aggregateRows,
  lastNMonths,
  barWidthPct,
  type BillRow,
  type FetchScope,
  type BillDirection,
} from "../../service/bill-stats";
import { moneyColors, moneyStyles } from "./money-theme";

export interface BillStatsPageProps {
  client?: CommerceClient;
  onBack?: () => void;
}

type Mode = "month" | "year";
type Dir = "expense" | "income" | "other";

function catIcon(category: string, direction: BillDirection): { icon: LucideIcon; color: string } {
  if (category === "微信红包") return { icon: Gift, color: "#FA5151" };
  if (category === "转账") return { icon: ArrowLeftRight, color: moneyColors.switchOn };
  if (category === "消费支出") return { icon: ShoppingBag, color: "#3B9BFF" };
  if (category === "退款") return { icon: Undo2, color: "#3B9BFF" };
  if (direction === "income") return { icon: CircleDollarSign, color: "#F59E0B" };
  return { icon: MoreHorizontal, color: moneyColors.ink2 };
}

export function BillStatsPage({ client: clientProp, onBack }: BillStatsPageProps) {
  const client = useMemo(() => clientProp ?? createCommerceClient(getWinCoreClient()), [clientProp]);
  const [rows, setRows] = useState<BillRow[]>([]);
  const [scope, setScope] = useState<FetchScope | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [mode, setMode] = useState<Mode>("month");
  const [dir, setDir] = useState<Dir>("expense");
  const [period, setPeriod] = useState<string>("");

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

  const monthKeys = useMemo(() => [...new Set(rows.map((r) => r.monthKey))].sort().reverse(), [rows]);
  const yearKeys = useMemo(() => [...new Set(rows.map((r) => r.yearKey))].sort().reverse(), [rows]);

  // 数据到达后默认选最新期间。
  useEffect(() => {
    if (!period) {
      if (mode === "month" && monthKeys[0]) setPeriod(monthKeys[0]);
      if (mode === "year" && yearKeys[0]) setPeriod(yearKeys[0]);
    }
  }, [period, mode, monthKeys, yearKeys]);

  function switchMode(next: Mode) {
    setMode(next);
    setPeriod("");
  }

  // periodFilter 每次 render 都是新对象字面量，直接放进 stats 依赖会让 useMemo 每次
  // render 都失效；先用 useMemo 按 [mode, period] 固定引用，stats 再依赖它。
  const periodFilter = useMemo(
    () => (mode === "month" ? { monthKey: period } : { yearKey: period }),
    [mode, period],
  );
  const stats = useMemo(
    () => aggregateRows(rows, { ...periodFilter, direction: dir }),
    [rows, periodFilter, dir],
  );
  const periodTotal = dir === "income" ? stats.incomeMinor : dir === "expense" ? stats.expenseMinor : stats.expenseMinor;

  // 柱图：月模式取近 6 个真实月份；年模式不画月柱（参考年账单为构成列表）。
  const chartMonths = useMemo(() => {
    if (mode !== "month") return [];
    const all = aggregateRows(rows, { direction: dir === "other" ? "expense" : dir }).monthly;
    return lastNMonths(all, 6);
  }, [rows, mode, dir]);
  const chartMax = dir === "income" ? stats.maxIncomeMinor : stats.maxExpenseMinor;

  const dirLabel = dir === "expense" ? "支出" : dir === "income" ? "收入" : "其他";

  return (
    <div style={moneyStyles.page} data-testid="bill-stats-page">
      {/* 绿色头图 */}
      <div style={{ background: moneyColors.switchOn, color: "#fff", padding: "10px 16px 20px" }}>
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 14 }}>
          <button type="button" onClick={onBack} style={{ border: "none", background: "transparent", color: "#fff", fontSize: 18, cursor: "pointer" }}>✕</button>
          <div style={{ display: "flex", gap: 28, fontSize: 17 }}>
            <button type="button" onClick={() => switchMode("month")} data-testid="stats-tab-month" style={{ border: "none", background: "transparent", color: mode === "month" ? "#fff" : "rgba(255,255,255,0.6)", fontWeight: mode === "month" ? 700 : 400, fontSize: 17, cursor: "pointer", borderBottom: mode === "month" ? "2px solid #fff" : "none", paddingBottom: 4 }}>
              月账单
            </button>
            <button type="button" onClick={() => switchMode("year")} data-testid="stats-tab-year" style={{ border: "none", background: "transparent", color: mode === "year" ? "#fff" : "rgba(255,255,255,0.6)", fontWeight: mode === "year" ? 700 : 400, fontSize: 17, cursor: "pointer", borderBottom: mode === "year" ? "2px solid #fff" : "none", paddingBottom: 4 }}>
              年账单
            </button>
          </div>
          <span style={{ width: 24 }} />
        </div>

        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 12 }}>
          <select
            value={period}
            onChange={(e) => setPeriod(e.target.value)}
            data-testid="stats-period"
            style={{ background: "transparent", border: "none", color: "#fff", fontSize: 18, fontWeight: 600, outline: "none", cursor: "pointer" }}
          >
            {(mode === "month" ? monthKeys : yearKeys).map((k) => (
              <option key={k} value={k} style={{ color: moneyColors.ink }}>
                {mode === "month" ? `${k.replace("-", "年")}月` : `${k}年`}
              </option>
            ))}
          </select>
          <div style={{ display: "flex", gap: 6 }}>
            {(["expense", "income", "other"] as Dir[]).map((d) => (
              <button
                key={d}
                type="button"
                onClick={() => setDir(d)}
                data-testid={`stats-dir-${d}`}
                style={{
                  border: dir === d ? "1px solid #fff" : "1px solid rgba(255,255,255,0.4)",
                  background: dir === d ? "rgba(255,255,255,0.18)" : "transparent",
                  color: "#fff",
                  borderRadius: 16,
                  padding: "4px 14px",
                  fontSize: 14,
                  cursor: "pointer",
                }}
              >
                {d === "expense" ? "支出" : d === "income" ? "收入" : "其他"}
              </button>
            ))}
          </div>
        </div>

        <div style={{ fontSize: 14, opacity: 0.92 }}>共 {stats.count} 笔，合计</div>
        <div style={{ fontSize: 40, fontWeight: 700, marginTop: 2, fontVariantNumeric: "tabular-nums" }} data-testid="stats-total">
          ¥{minorToYuan(periodTotal)}
        </div>
      </div>

      <div style={moneyStyles.body}>
        {scope && (
          <div style={moneyStyles.bannerInfo}>
            统计基于已拉取的 {scope.fetched} 条 / {scope.pages} 页流水{scope.complete ? "（已到末页）" : "（达到分页上限，非全量）"}。
          </div>
        )}
        {error && <div style={moneyStyles.bannerError}>{error}</div>}
        {loading && <div style={moneyStyles.muted}>加载中…</div>}
        {!loading && rows.length === 0 && !error && (
          <div style={{ ...moneyStyles.card, textAlign: "center", color: moneyColors.ink3, padding: "40px 16px" }} data-testid="stats-empty">
            暂无账单数据
          </div>
        )}

        {mode === "month" && chartMonths.length > 0 && (
          <div style={moneyStyles.card}>
            <div style={{ fontWeight: 600, marginBottom: 16 }}>每月{dirLabel}对比</div>
            <div style={{ display: "flex", alignItems: "flex-end", gap: 10, height: 170, paddingTop: 24 }}>
              {chartMonths.map((m) => {
                const value = dir === "income" ? m.incomeMinor : m.expenseMinor;
                const pct = barWidthPct(value, chartMax);
                const active = m.monthKey === period;
                return (
                  <div key={m.monthKey} style={{ flex: 1, display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "flex-end", height: "100%" }}>
                    <div style={{ fontSize: 11, color: active ? moneyColors.switchOn : moneyColors.ink3, marginBottom: 4, fontVariantNumeric: "tabular-nums" }}>
                      {BigInt(value) > 0n ? `¥${minorToYuan(value)}` : ""}
                    </div>
                    <div
                      style={{
                        width: "60%",
                        minHeight: value === "0" ? 2 : 4,
                        height: `${Math.max(pct, value === "0" ? 2 : 4)}%`,
                        background: active ? moneyColors.switchOn : "rgba(7,193,96,0.28)",
                        borderRadius: "4px 4px 0 0",
                      }}
                    />
                    <div style={{ fontSize: 11, color: moneyColors.ink3, marginTop: 6 }}>{Number(m.monthKey.slice(5))}月</div>
                  </div>
                );
              })}
            </div>
          </div>
        )}

        <div style={moneyStyles.card}>
          <div style={{ fontWeight: 600, marginBottom: 12 }}>{mode === "year" ? `${period}年${dirLabel}构成` : `当月${dirLabel}构成`}</div>
          {stats.categories.length === 0 && <div style={moneyStyles.muted}>该期间暂无{dirLabel}分类数据</div>}
          {stats.categories.map((c) => {
            const meta = catIcon(c.category, dir);
            const Icon = meta.icon;
            return (
              <div key={c.category} style={{ display: "flex", alignItems: "center", gap: 12, padding: "10px 0" }} data-testid={`stats-cat-${c.category}`}>
                <Icon size={22} strokeWidth={1.7} color={meta.color} />
                <span style={{ fontSize: 15, width: 72, flex: "0 0 auto" }}>{c.category}</span>
                <div style={{ flex: 1, height: 8, borderRadius: 4, background: moneyColors.field, overflow: "hidden" }}>
                  <div style={{ width: `${c.ratioBp / 100}%`, height: "100%", background: meta.color, borderRadius: 4 }} />
                </div>
                <span style={{ fontSize: 15, fontWeight: 600, fontVariantNumeric: "tabular-nums", width: 92, textAlign: "right" }}>
                  ¥{minorToYuan(c.minor)}
                </span>
              </div>
            );
          })}
        </div>

        <div style={{ ...moneyStyles.caption, padding: "4px 4px 12px", lineHeight: 1.6 }}>
          分类由流水 memo 文本启发式归类（服务端暂未返回交易类型字段），未命中归「其他」；占比 = 分类金额 / 同方向合计，合计为 0 时不绘制占比。
        </div>
      </div>
    </div>
  );
}
