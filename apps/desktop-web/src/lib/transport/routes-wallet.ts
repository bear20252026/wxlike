/** 钱包域路由表：URL → action →（响应投影）。B3 从 core-transport.ts 拆出（issue #527）。 */
import { ACTIONS } from "../../shell/core-contract";
import type { Json } from "../http";
import type { WalletRoute } from "./types";
import {
  ledgerRow,
  needArray,
  needBoolean,
  needNumber,
  needString,
  optionalNumberOrNull,
  redpacketRecord,
} from "./projection";

/**
 * 钱包 action 的名字只在 `shell/core-contract.ts` 的 `ACTIONS` 里有一份；这里只是
 * 给路由表起个短别名，避免在本文件再抄一遍字符串（#296 定的"名单只留一处"）。
 */
const WALLET_ACTIONS = {
  balanceGet: ACTIONS.walletBalanceGet,
  ledgerPage: ACTIONS.walletLedgerPage,
  transfer: ACTIONS.walletTransfer,
  redpacketCreate: ACTIONS.walletRedpacketCreate,
  redpacketList: ACTIONS.walletRedpacketList,
  redpacketGet: ACTIONS.walletRedpacketGet,
  redpacketClaim: ACTIONS.walletRedpacketClaim,
} as const;

// ---------------------------------------------------------------------------
// 钱包路由表：URL → action →（响应投影）
// ---------------------------------------------------------------------------



export const WALLET_ROUTES: readonly WalletRoute[] = [
  {
    method: "GET",
    pattern: "/api/wallet/balance",
    action: WALLET_ACTIONS.balanceGet,
    toParams: () => ({}),
    // 桥：{balance_minor, currency}；api.ts：{balance}（整数分）
    project: (data) => ({ balance: needNumber(data, "balance_minor"), currency: needString(data, "currency") }),
  },
  {
    method: "GET",
    pattern: "/api/wallet/ledger",
    action: WALLET_ACTIONS.ledgerPage,
    toParams: ({ query }) => {
      const params: Json = {};
      const since = query.get("since");
      const limit = query.get("limit");
      if (since !== null) params.since = Number(since);
      if (limit !== null) params.limit = Number(limit);
      return params;
    },
    project: (data) => ({
      entries: needArray(data, "items").map((row) => ledgerRow(row)),
      cursor: optionalNumberOrNull(data, "next_cursor"),
      has_more: needBoolean(data, "has_more"),
    }),
  },
  {
    method: "POST",
    pattern: "/api/wallet/transfer",
    action: WALLET_ACTIONS.transfer,
    // api.ts 发的是服务端字段名 amount（整数分），桥的入参叫 amount_minor。
    toParams: (_match, body) => ({
      to_uid: body.to_uid,
      amount_minor: body.amount,
      memo: body.memo ?? null,
    }),
    project: (data) => ({ transfer_id: needString(data, "transfer_id") }),
  },
  {
    method: "POST",
    pattern: "/api/wallet/redpacket",
    action: WALLET_ACTIONS.redpacketCreate,
    toParams: (_match, body) => ({
      amount_minor: body.amount,
      count: body.count,
      memo: body.memo ?? null,
      conv_id: body.conv_id ?? null,
    }),
    project: (data) => ({ redpacket_id: needString(data, "redpacket_id") }),
  },
  {
    method: "GET",
    pattern: "/api/wallet/redpacket",
    action: WALLET_ACTIONS.redpacketList,
    toParams: ({ query }) => {
      const params: Json = {};
      const limit = query.get("limit");
      if (limit !== null) params.limit = Number(limit);
      return params;
    },
    // 桥对这条如实回 NOT_IMPLEMENTED（服务端没有红包列表路由），所以没有可投影的
    // 数据形状；本条存在的意义是让这个路径"登记在册"，不会偷偷回落到旧 HTTP。
  },
  {
    method: "GET",
    pattern: "/api/wallet/redpacket/:redpacket_id",
    action: WALLET_ACTIONS.redpacketGet,
    toParams: (match) => ({ redpacket_id: match.params.redpacket_id }),
    project: (data) => redpacketRecord(data),
  },
  {
    method: "POST",
    pattern: "/api/wallet/redpacket/:redpacket_id/claim",
    action: WALLET_ACTIONS.redpacketClaim,
    toParams: (match) => ({ redpacket_id: match.params.redpacket_id }),
    // 桥：{redpacket_id, amount_minor}；api.ts 读 {amount}
    project: (data) => ({ amount: needNumber(data, "amount_minor"), redpacket_id: needString(data, "redpacket_id") }),
  },
];

export function walletRouteCensus(): string[] {
  return WALLET_ROUTES.map((route) => `${route.method} ${route.pattern} -> ${route.action}`);
}
