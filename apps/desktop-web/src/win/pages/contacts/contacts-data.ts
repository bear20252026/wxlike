/** 通讯录组本地演示数据（中性夹具；不修改共享 data.ts）。 */
import { CONTACTS } from "../../data";

export interface ContactEntry {
  id: string;
  label: string;
  /** 右侧未读角标（红底白字），与 count 互斥 */
  badge?: number;
  /** 右侧灰色计数 */
  count?: number;
}

/** 顶部功能入口：新的朋友 / 群聊 / 标签 / 内容号（品牌中性化：公众号→内容号）。 */
export const CONTACT_ENTRIES: ContactEntry[] = [
  { id: "new-friends", label: "新的朋友", badge: CONTACTS["新的朋友"] },
  { id: "groups", label: "群聊", count: CONTACTS["群聊"] },
  { id: "tags", label: "标签", count: CONTACTS["标签"] },
  { id: "channels", label: "内容号", count: CONTACTS["公众号"] },
];

export interface ContactPerson {
  id: string;
  name: string;
  sub?: string;
  letter: string;
  star?: boolean;
}

/** 字母分组联系人（A–Z），名称为演示夹具。 */
export const CONTACT_GROUPS_LOCAL: { letter: string; people: ContactPerson[] }[] = [
  {
    letter: "A",
    people: [
      { id: "p-helen", name: "Helen", letter: "A", star: true, sub: "星标朋友" },
      { id: "p-a00kai", name: "A00凯【接推广】急事…", letter: "A" },
      { id: "p-ai-xu", name: "Ai订阅找我-姓许", letter: "A" },
      { id: "p-anqi", name: "安琪", letter: "A" },
    ],
  },
  {
    letter: "B",
    people: [
      { id: "p-bear", name: "Bear", letter: "B", sub: "WxLike 账号" },
      { id: "p-baba", name: "爸爸", letter: "B" },
      { id: "p-boduoli", name: "波多哩", letter: "B" },
    ],
  },
  {
    letter: "C",
    people: [
      { id: "p-chenmin", name: "陈敏", letter: "C" },
      { id: "p-chensheng", name: "陈胜", letter: "C" },
      { id: "p-catpaw", name: "CatPaw 客服", letter: "C" },
    ],
  },
  {
    letter: "L",
    people: [
      { id: "p-lekao", name: "乐考火箭班", letter: "L" },
      { id: "p-linxi", name: "林曦", letter: "L" },
    ],
  },
  {
    letter: "M",
    people: [
      { id: "p-mama", name: "妈妈", letter: "M" },
      { id: "p-mrt", name: "Mr.T", letter: "M" },
    ],
  },
  {
    letter: "W",
    people: [
      { id: "p-wanggang", name: "王刚", letter: "W" },
      { id: "p-wenzai", name: "文仔", letter: "W" },
    ],
  },
  {
    letter: "Z",
    people: [
      { id: "p-zhangyuting", name: "张宇婷", letter: "Z" },
      { id: "p-zhirong", name: "志荣", letter: "Z" },
    ],
  },
];

export const CONTACT_INDEX_LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZ".split("");

export function findContact(id?: string): ContactPerson | undefined {
  if (!id) return undefined;
  for (const g of CONTACT_GROUPS_LOCAL) {
    const hit = g.people.find((p) => p.id === id);
    if (hit) return hit;
  }
  return undefined;
}
