import { Search } from "../ui";
import { useBreakpoint } from "../theme";
import { ContactsCompactList, ContactsDetail, ContactsIndexBar, ContactsListBody } from "./contacts/contacts-view";

/**
 * 通讯录组（Windows v5）。
 * 导出契约：ContactsList() 左侧列表列；ContactsContent({ id }) 右侧内容区。
 * Compact/Mini 档由 main.tsx 切到 content pane：无选中时在内容区单列铺满列表（25 用例）。
 */
export function ContactsList() {
  return (
    <section className="wx-list contacts-list" aria-label="通讯录">
      <div className="wx-list__head">
        <Search placeholder="搜索" />
      </div>
      <div className="wx-list__body">
        <ContactsListBody />
      </div>
      <ContactsIndexBar />
    </section>
  );
}

export function ContactsContent({ id }: { id?: string }) {
  const { bp } = useBreakpoint();
  const compact = bp === "compact" || bp === "mini";

  if (compact && !id) {
    return <ContactsCompactList />;
  }

  return (
    <div className="wx-content">
      <ContactsDetail id={id} />
    </div>
  );
}
