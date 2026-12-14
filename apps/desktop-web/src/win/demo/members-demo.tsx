import { Icon } from "../icons";
import { Avatar, Search, useToast } from "../ui";
import { GROUP_INFO, GROUP_MEMBERS } from "../data";

/* ========================================================================== */
/* 演示态群成员面板（Wave 1 基线 DOM/class，reference 17 右侧成员栏）。          */
/* P3-S2 Task4：从 win/pages/chat/members.tsx 迁入 win/demo/。                  */
/* 仅在显式 isDemoMode() 分支由 MembersPanel 经 React.lazy + 动态 import 加载，  */
/* 不进入生产静态依赖图；其中的 toast 均为演示态本地反馈，不调用任何真实动作。    */
/* 生产默认走 members.tsx 的 RealMembersPanel（relations.group.members 真数据）。 */
/* ========================================================================== */

export function DemoMembersPanel({ onClose }: { onClose?: () => void }) {
  const toast = useToast();
  return (
    <aside className="wx-rightpanel" data-drawer="true" aria-label="群成员">
      <div className="wx-c2-members-head">
        <Search placeholder="搜索群成员" />
        <button
          type="button"
          className="wx-iconbtn wx-c2-drawer-close"
          aria-label="关闭成员栏"
          title="关闭成员栏"
          onClick={onClose}
        >
          <Icon name="close" size={16} />
        </button>
      </div>

      <div className="wx-c2-members">
        {GROUP_MEMBERS.map((name, i) => (
          <button
            key={`${name}-${i}`}
            type="button"
            className="wx-c2-member"
            onClick={() => toast(`查看成员 ${name}（演示态）`)}
          >
            <Avatar name={name} size={40} radius={4} />
            <span className="wx-c2-member__name">{name}</span>
          </button>
        ))}
        <button
          type="button"
          className="wx-c2-member wx-c2-member--add"
          onClick={() => toast("添加成员（演示态）")}
        >
          <span className="wx-c2-member__addbox">
            <Icon name="plus" size={20} />
          </span>
          <span className="wx-c2-member__name">添加</span>
        </button>
      </div>

      <button type="button" className="wx-c2-more" onClick={() => toast("查看更多成员（演示态）")}>
        查看更多
        <Icon name="chevronDown" size={13} />
      </button>

      <div className="wx-c2-info">
        <div className="wx-c2-infoblock">
          <div className="wx-c2-infolabel">群聊名称</div>
          <div className="wx-c2-infovalue wx-c2-infovalue--single">{GROUP_INFO.name}</div>
        </div>

        <div className="wx-c2-infoblock">
          <div className="wx-c2-infolabel">群公告</div>
          <button
            type="button"
            className="wx-c2-info-row"
            onClick={() => toast("群公告（演示态）")}
          >
            <Icon name="mute" size={15} style={{ color: "var(--wx-warning)" }} />
            <span className="wx-c2-info-row__text">
              <span className="wx-c2-info-row__link">{GROUP_INFO.announcement}</span>
              <span className="wx-c2-info-row__sub">欢迎加入本群交流！</span>
            </span>
            <Icon name="chevronRight" size={14} />
          </button>
        </div>

        <div className="wx-c2-infoblock">
          <div className="wx-c2-infolabel">备注</div>
          <div className="wx-c2-infovalue wx-c2-infovalue--muted">{GROUP_INFO.remark}</div>
        </div>

        <div className="wx-c2-infoblock">
          <div className="wx-c2-infolabel">我在本群的昵称</div>
          <div className="wx-c2-infovalue">{GROUP_INFO.myNick}</div>
        </div>

        <button
          type="button"
          className="wx-c2-infoblock wx-c2-info-row"
          onClick={() => toast("群二维码（演示态）")}
        >
          <span className="wx-c2-infolabel" style={{ margin: 0, flex: 1 }}>
            群二维码
          </span>
          <Icon name="qr" size={16} />
          <Icon name="chevronRight" size={14} />
        </button>
      </div>
    </aside>
  );
}
