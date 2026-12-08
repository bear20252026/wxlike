import { useState, type CSSProperties } from "react";
import { Icon } from "../../icons";
import { Modal, Switch, useToast } from "../../ui";

const NAV = [
  { id: "account", label: "账号与存储", icon: "account" },
  { id: "general", label: "通用", icon: "gear" },
  { id: "shortcuts", label: "快捷键", icon: "keyboard" },
  { id: "notify", label: "通知", icon: "bell" },
  { id: "plugins", label: "插件", icon: "plugin" },
  { id: "about", label: "关于", icon: "info" },
] as const;

/** Group settings modal (reference 21): left nav + grouped rows, switches, selects.
 *  win.css turns .wx-setmodal into full-screen at <=759px and .wx-modal at <=559px. */
export function GroupSettingsModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [nav, setNav] = useState<(typeof NAV)[number]["id"]>("general");
  const [autoTranslate, setAutoTranslate] = useState(false);
  const [readonlyFiles, setReadonlyFiles] = useState(true);
  const [searchHistory, setSearchHistory] = useState(true);
  const [fontSize, setFontSize] = useState(42);
  const toast = useToast();

  return (
    <Modal
      open={open}
      onClose={onClose}
      width={620}
      height={548}
      className="wx-setmodal wx-c2-setmodal"
    >
      <button
        type="button"
        className="wx-c2-modal-close wx-iconbtn"
        aria-label="关闭"
        title="关闭"
        onClick={onClose}
      >
        <Icon name="close" size={16} />
      </button>

      <div className="wx-setmodal__body">
        <nav className="wx-setnav" aria-label="设置分组">
          {NAV.map((n) => (
            <button
              key={n.id}
              type="button"
              className="wx-setnav__item"
              aria-selected={nav === n.id}
              onClick={() => setNav(n.id)}
            >
              <Icon name={n.icon} size={17} />
              {n.label}
            </button>
          ))}
        </nav>

        <div className="wx-setpane wx-c2-setpane">
          {nav === "general" ? (
            <>
              <div className="wx-c2-set-title">界面与显示</div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">外观</div>
                </div>
                <button
                  type="button"
                  className="wx-c2-select"
                  onClick={() => toast("外观切换（演示态）")}
                >
                  浅色模式
                  <Icon name="checkCircle" size={15} style={{ color: "var(--wx-brand)" }} />
                </button>
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">字体大小</div>
                </div>
                <div className="wx-c2-slider">
                  <input
                    type="range"
                    min={0}
                    max={100}
                    value={fontSize}
                    onChange={(e) => setFontSize(Number(e.target.value))}
                    style={{ "--fill": `${fontSize}%` } as CSSProperties}
                    aria-label="字体大小"
                  />
                  <div className="wx-c2-slider__labels">
                    <span>小</span>
                    <span>标准</span>
                    <span>大</span>
                  </div>
                </div>
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">语言</div>
                </div>
                <button
                  type="button"
                  className="wx-c2-select"
                  onClick={() => toast("语言切换（演示态）")}
                >
                  跟随系统
                  <Icon name="checkCircle" size={15} style={{ color: "var(--wx-brand)" }} />
                </button>
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">将文字翻译为</div>
                  <div className="wx-c2-setrow__desc">
                    在聊天、网页及图片中使用翻译功能时，文字会被翻译为所选语言。
                  </div>
                </div>
                <button
                  type="button"
                  className="wx-c2-select"
                  onClick={() => toast("翻译语言（演示态）")}
                >
                  当前系统使用的语言
                  <Icon name="checkCircle" size={15} style={{ color: "var(--wx-brand)" }} />
                </button>
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">自动翻译聊天中收到的消息</div>
                  <div className="wx-c2-setrow__desc">开启后，所有聊天收到的消息会被自动翻译。</div>
                </div>
                <Switch checked={autoTranslate} onChange={setAutoTranslate} label="自动翻译聊天消息" />
              </div>

              <div className="wx-c2-set-title wx-c2-set-title--gap">功能</div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">以只读的方式打开聊天中的文件</div>
                  <div className="wx-c2-setrow__desc">开启后，可保护聊天中的文件不被修改。</div>
                </div>
                <Switch checked={readonlyFiles} onChange={setReadonlyFiles} label="只读打开聊天文件" />
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">显示网络搜索历史</div>
                </div>
                <Switch checked={searchHistory} onChange={setSearchHistory} label="显示网络搜索历史" />
              </div>
            </>
          ) : (
            <div className="wx-c2-set-placeholder">
              「{NAV.find((n) => n.id === nav)?.label}」由其它设置组实现（演示态）
            </div>
          )}
        </div>
      </div>
    </Modal>
  );
}
