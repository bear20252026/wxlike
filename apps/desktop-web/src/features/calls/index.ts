/**
 * G09 通话/直播桌面端 feature 出口。
 * 页面只经 core_dispatch（useCallsClient → call 与 rtc 命名空间），不直接 fetch。
 * W1 挂载路由时从这里引入页面组件；shell ACTIONS 由 W1 登记 actions.ts 的 id。
 */
export { CALL_ACTIONS } from "./actions";
export type {
  CallsDispatch,
  InviteParams,
  AcceptParams,
  TrackMuteParams,
  CameraParams,
  DeviceSelectParams,
  TurnCredentialsParams,
  RecordingRequestParams,
  RecordingConsentParams,
  LiveWatchParams,
  LiveLeaveParams,
  CallSessionStateData,
  CallRecordData,
  CallRecordsData,
  DeviceListData,
  TurnCredentialsData,
  E2eeStatusData,
  LiveWatchData,
} from "./actions";
export { CallsClient } from "./core-client";
export { useCallsClient } from "./use-calls-client";
export { CallWorkspace } from "./CallWorkspace";
export type { CallWorkspaceProps, CallWorkspacePhase, CallWorkspaceInitial } from "./CallWorkspace";
export { CallRecordsPage } from "./CallRecordsPage";
export type { CallRecordsPageProps } from "./CallRecordsPage";
export { DevicePanel } from "./DevicePanel";
export type { DevicePanelProps } from "./DevicePanel";
export { LiveWatchPage } from "./LiveWatchPage";
export type { LiveWatchPageProps, LiveWatchPhase } from "./LiveWatchPage";
