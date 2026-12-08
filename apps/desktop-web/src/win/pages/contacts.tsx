import { useState } from "react";
import { Search } from "../ui";
import { useBreakpoint } from "../theme";
import { isDemoMode } from "../demo";
import { ContactsCompactList, ContactsDetail, ContactsIndexBar, ContactsListBody } from "./contacts/contacts-view";
import { RealContactsCompactList, RealContactsDetail, RealContactsListBody } from "./contacts/contacts-real";

/**
 * 通讯录组（Windows v5）。
 * 导出契约：ContactsList() 左侧列表列；ContactsContent({ id }) 右侧内容区。
 * Compact/Mini 档由 main.tsx 切到 content pane：无选中时在内容区单列铺满列表（25 用例）。
 *
 * 演示态（?demo=1）：原样渲染 contacts-view fixture，DOM/class 与基线一致；
 * 真实态：纯 service（contact.list / incomingRequests / conversation.ensure 等）。
 */
export function ContactsList() {
  const { bp } = useBreakpoint();
  const demo = isDemoMode();
  const [query, setQuery] = useState("");
  // 24 宽版（Medium 档）基线中 Helen 为选中灰态；Wide 档 18/08 无选中。
  const selectedId = demo && bp === "medium" ? "p-helen" : undefined;

  return (
    <section className="wx-list contacts-list" aria-label="通讯录">
      <div className="wx-list__head">
        {demo ? (
          <Search placeholder="搜索" />
        ) : (
          <Search placeholder="搜索" value={query} onChange={setQuery} />
        )}
      </div>
      <div className="wx-list__body">
        {demo ? (
          <ContactsListBody selectedId={selectedId} />
        ) : (
          <RealContactsListBody query={query} />
        )}
      </div>
      <ContactsIndexBar />
    </section>
  );
}

export function ContactsContent({ id }: { id?: string }) {
  const { bp } = useBreakpoint();
  const compact = bp === "compact" || bp === "mini";
  const demo = isDemoMode();

  if (compact && !id) {
    return demo ? <ContactsCompactList /> : <RealContactsCompactList />;
  }

  return (
    <div className="wx-content">
      {demo ? <ContactsDetail id={id} /> : <RealContactsDetail id={id} />}
    </div>
  );
}
