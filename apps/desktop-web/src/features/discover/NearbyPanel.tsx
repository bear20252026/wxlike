/**
 * G07-03 附近的人 / 摇一摇 + G07-08 位置消息 / 实时共享入口。
 *
 * 附近检索与摇一摇走 location.geo.* / location.match.*（服务端已挂
 * /api/v1/nearby、/api/v1/shake，含节流、去重、一次性提案与过期）。
 * POI 导航与实时位置共享的桥动作在供应商/组合根就绪前由桥显式回
 * NOT_IMPLEMENTED，面板展示真实原因，不返回假附近列表或假轨迹。
 */

import { useState } from "react";
import {
  DISCOVER_ACTIONS,
  discoverCall,
  discoverErrorText,
} from "./actions";

export function NearbyPanel() {
  const [lat, setLat] = useState("30.3352");
  const [lng, setLng] = useState("111.2864");
  const [radiusM, setRadiusM] = useState("500");
  const [ticketId, setTicketId] = useState("");
  const [proposalId, setProposalId] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [result, setResult] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function run(label: string, action: string, params: Record<string, unknown>) {
    setError(null);
    setResult(null);
    setBusy(label);
    try {
      const data = await discoverCall<Record<string, unknown>>(action, params);
      setResult(JSON.stringify(data, null, 2));
    } catch (err) {
      setError(discoverErrorText(err));
    } finally {
      setBusy(null);
    }
  }

  const coords = () => ({
    lat: Number(lat),
    lng: Number(lng),
    radius_m: Number(radiusM),
  });

  return (
    <section className="g07-panel" data-testid="g07-nearby-panel">
      <h3>附近 / 摇一摇 / 位置共享</h3>
      <p className="g07-hint">
        附近与摇一摇需先显式授权位置；摇一摇匹配有节流、去重与一次性提案过期。
        POI 导航依赖地图供应商，实时位置共享依赖 G03 会话授权，未就绪时如实报错。
      </p>

      <div className="g07-grid">
        <label>
          纬度
          <input data-testid="g07-geo-lat" value={lat} onChange={(e) => setLat(e.target.value)} />
        </label>
        <label>
          经度
          <input data-testid="g07-geo-lng" value={lng} onChange={(e) => setLng(e.target.value)} />
        </label>
        <label>
          半径(米)
          <input data-testid="g07-geo-radius" value={radiusM} onChange={(e) => setRadiusM(e.target.value)} />
        </label>
      </div>

      <div className="g07-actions">
        <button
          type="button"
          data-testid="g07-geo-optin"
          disabled={busy !== null}
          onClick={() => run("optin", DISCOVER_ACTIONS.geoOptIn, {})}
        >
          开启附近可见
        </button>
        <button
          type="button"
          data-testid="g07-geo-publish"
          disabled={busy !== null}
          onClick={() => run("publish", DISCOVER_ACTIONS.geoPublish, coords())}
        >
          上报我的位置
        </button>
        <button
          type="button"
          data-testid="g07-geo-nearby"
          disabled={busy !== null}
          onClick={() => run("nearby", DISCOVER_ACTIONS.geoNearby, coords())}
        >
          查询附近
        </button>
        <button
          type="button"
          data-testid="g07-geo-revoke"
          disabled={busy !== null}
          onClick={() => run("revoke", DISCOVER_ACTIONS.geoRevoke, {})}
        >
          关闭位置可见
        </button>
      </div>

      <h4>摇一摇匹配</h4>
      <div className="g07-actions">
        <button
          type="button"
          data-testid="g07-shake-start"
          disabled={busy !== null}
          onClick={() => run("start", DISCOVER_ACTIONS.matchStart, coords())}
        >
          开始摇一摇
        </button>
        <input
          data-testid="g07-shake-ticket"
          value={ticketId}
          onChange={(e) => setTicketId(e.target.value)}
          placeholder="ticket_id"
        />
        <button
          type="button"
          data-testid="g07-shake-join"
          disabled={busy !== null || !ticketId.trim()}
          onClick={() =>
            run("join", DISCOVER_ACTIONS.matchJoin, { ticket_id: ticketId.trim() })
          }
        >
          加入匹配
        </button>
        <input
          data-testid="g07-shake-proposal"
          value={proposalId}
          onChange={(e) => setProposalId(e.target.value)}
          placeholder="proposal_id"
        />
        <button
          type="button"
          data-testid="g07-shake-confirm"
          disabled={busy !== null || !proposalId.trim()}
          onClick={() =>
            run("confirm", DISCOVER_ACTIONS.matchConfirm, { proposal_id: proposalId.trim() })
          }
        >
          确认匹配
        </button>
        <button
          type="button"
          data-testid="g07-shake-cancel"
          disabled={busy !== null || !ticketId.trim()}
          onClick={() =>
            run("cancel", DISCOVER_ACTIONS.matchCancel, { ticket_id: ticketId.trim() })
          }
        >
          取消匹配
        </button>
      </div>

      <h4>POI 导航与实时位置共享</h4>
      <div className="g07-actions">
        <button
          type="button"
          data-testid="g07-poi-search"
          disabled={busy !== null}
          onClick={() => run("poi", DISCOVER_ACTIONS.poiSearch, { query: "咖啡店", ...coords() })}
        >
          搜索附近 POI
        </button>
        <button
          type="button"
          data-testid="g07-share-start"
          disabled={busy !== null}
          onClick={() => run("share", DISCOVER_ACTIONS.shareStart, coords())}
        >
          发起实时位置共享
        </button>
        <button
          type="button"
          data-testid="g07-share-stop"
          disabled={busy !== null}
          onClick={() => run("share-stop", DISCOVER_ACTIONS.shareStop, {})}
        >
          停止共享
        </button>
      </div>

      {error ? (
        <div role="alert" data-testid="g07-nearby-error" className="g07-error">
          {error}
        </div>
      ) : null}
      {result ? (
        <pre data-testid="g07-nearby-result" className="g07-result">
          {result}
        </pre>
      ) : null}
    </section>
  );
}
