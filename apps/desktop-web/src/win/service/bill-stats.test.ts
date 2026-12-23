/**
 * 账单聚合测试：整数分累加、方向取符号、分类未知归其他、除零保护、
 * 柱图缩放、按月分组、分页范围标注。禁止浮点累加。
 */
import { describe, it, expect, vi } from "vitest";
import {
  classifyDirection,
  classifyCategory,
  toBillRow,
  aggregateRows,
  ratioBp,
  barWidthPct,
  lastNMonths,
  fetchAllStatement,
  type BillRow,
} from "@service/bill-stats";
import type { CommerceClient, StatementEntry } from "@service/commerce";

function entry(over: Partial<StatementEntry> & { entryId: string; minor: string }): StatementEntry {
  return {
    journalId: `j-${over.entryId}`,
    amount: { minor: over.minor, currency: "CNY" },
    memo: over.memo ?? "",
    createdAt: over.createdAt ?? "2026-12-01T10:00:00.000Z",
    ...over,
  } as StatementEntry;
}

function row(over: Partial<BillRow> & { signedMinor: string }): BillRow {
  const base = toBillRow(entry({ entryId: over.entryId ?? "x", minor: over.signedMinor, memo: over.memo, createdAt: over.createdAt }));
  return { ...base, ...over };
}

describe("方向与分类（真实字段 + 启发式边界）", () => {
  it("方向由带符号金额判定", () => {
    expect(classifyDirection("-300")).toBe("expense");
    expect(classifyDirection("300")).toBe("income");
    expect(classifyDirection("0")).toBe("other");
    expect(classifyDirection("bad")).toBe("other");
  });

  it("分类按 memo 关键词，未命中归其他（不臆造）", () => {
    expect(classifyCategory("微信红包-来自A", "income")).toBe("微信红包");
    expect(classifyCategory("转账给妈妈", "expense")).toBe("转账");
    expect(classifyCategory("扫二维码付款-商户", "expense")).toBe("消费支出");
    expect(classifyCategory("一笔未知备注", "expense")).toBe("其他");
  });

  it("toBillRow 保留符号绝对值与月份键", () => {
    const r = toBillRow(entry({ entryId: "e1", minor: "-1234", memo: "x", createdAt: "2026-12-12T14:02:00.000Z" }));
    expect(r.signedMinor).toBe("-1234");
    expect(r.absMinor).toBe("1234");
    expect(r.direction).toBe("expense");
    expect(r.monthKey).toBe("2026-12");
    expect(r.yearKey).toBe("2026");
  });
});

describe("aggregateRows 整数分聚合", () => {
  const rows: BillRow[] = [
    row({ entryId: "1", signedMinor: "-1000", memo: "扫码付款-餐厅", monthKey: "2026-12", yearKey: "2026", category: "消费支出" }),
    row({ entryId: "2", signedMinor: "-3000", memo: "转账", monthKey: "2026-12", yearKey: "2026", category: "转账" }),
    row({ entryId: "3", signedMinor: "2000", memo: "二维码收款", monthKey: "2026-12", yearKey: "2026", category: "收款" }),
    row({ entryId: "4", signedMinor: "-500", memo: "消费", monthKey: "2026-11", yearKey: "2026", category: "消费支出" }),
  ];

  it("支出/收入合计用 BigInt 整数分，不做浮点", () => {
    const s = aggregateRows(rows);
    expect(s.expenseMinor).toBe("4500"); // 1000+3000+500
    expect(s.incomeMinor).toBe("2000");
    expect(s.count).toBe(4);
  });

  it("按方向过滤后分类占比基点正确，合计 0 不除零", () => {
    const exp = aggregateRows(rows, { direction: "expense" });
    const consume = exp.categories.find((c) => c.category === "消费支出");
    expect(consume?.minor).toBe("1500"); // 1000+500
    expect(consume?.ratioBp).toBe(3333); // 1500/4500
    const empty = aggregateRows([], { direction: "expense" });
    expect(empty.categories).toEqual([]);
    expect(empty.expenseMinor).toBe("0");
    expect(ratioBp("100", "0")).toBe(0);
  });

  it("按月分组并可取近 N 个月（不补假月）", () => {
    const s = aggregateRows(rows);
    expect(s.monthly.map((m) => m.monthKey)).toEqual(["2026-11", "2026-12"]);
    expect(s.monthly[1].expenseMinor).toBe("4000");
    expect(s.monthly[1].incomeMinor).toBe("2000");
    expect(lastNMonths(s.monthly, 1).map((m) => m.monthKey)).toEqual(["2026-12"]);
  });

  it("柱高按最大值缩放，全 0 返回 0 不画假高度", () => {
    expect(barWidthPct("3000", "4500")).toBe(66);
    expect(barWidthPct("0", "0")).toBe(0);
    expect(barWidthPct("100", "0")).toBe(0);
  });

  it("期间过滤 monthKey/yearKey", () => {
    const dec = aggregateRows(rows, { monthKey: "2026-12" });
    expect(dec.count).toBe(3);
    const y2025 = aggregateRows(rows, { yearKey: "2025" });
    expect(y2025.count).toBe(0);
  });
});

describe("fetchAllStatement 分页范围", () => {
  it("循环到末页并标注 complete", async () => {
    const walletStatement = vi
      .fn()
      .mockResolvedValueOnce({
        items: [entry({ entryId: "e1", minor: "-100" })],
        nextCursor: "2",
        hasMore: true,
      })
      .mockResolvedValueOnce({
        items: [entry({ entryId: "e2", minor: "200" })],
        nextCursor: null,
        hasMore: false,
      });
    const client = { walletStatement } as unknown as CommerceClient;
    const result = await fetchAllStatement(client, { pageLimit: 100 });
    expect(result.scope).toMatchObject({ pages: 2, fetched: 2, complete: true, capped: false });
    expect(result.rows.map((r) => r.entryId)).toEqual(["e1", "e2"]);
    expect(walletStatement.mock.calls[1][0]).toBe("2");
  });

  it("达到 maxPages 上限时标 capped/complete=false，不冒充全量", async () => {
    const walletStatement = vi.fn().mockResolvedValue({
      items: [entry({ entryId: "e1", minor: "-100" })],
      nextCursor: "9",
      hasMore: true,
    });
    const client = { walletStatement } as unknown as CommerceClient;
    const result = await fetchAllStatement(client, { maxPages: 1, pageLimit: 100 });
    expect(result.scope.capped).toBe(true);
    expect(result.scope.complete).toBe(false);
    expect(result.scope.pages).toBe(1);
  });
});
