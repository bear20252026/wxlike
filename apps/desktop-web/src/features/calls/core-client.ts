/**
 * G09 通话域 core_dispatch 客户端。
 *
 * 所有方法都只通过注入的 `CallsDispatch`（来自 shell `useCoreAction`）走
 * `call.*`/`rtc.*` action；不直接 fetch、不新增 raw IPC。方法返回原始
 * `ActionResponse`，由页面决定如何渲染成功 data 或真实 error.message。
 */

import type { ActionResponse } from "../../shell/core-contract";
import {
  CALL_ACTIONS,
  type CallRecordsData,
  type CallSessionStateData,
  type CameraParams,
  type CallsDispatch,
  type DeviceListData,
  type DeviceSelectParams,
  type E2eeStatusData,
  type InviteParams,
  type LiveLeaveParams,
  type LiveWatchData,
  type LiveWatchParams,
  type RecordingConsentParams,
  type RecordingRequestParams,
  type TrackMuteParams,
  type TrackSwitchParams,
  type TurnCredentialsData,
  type TurnCredentialsParams,
} from "./actions";

export class CallsClient {
  constructor(private readonly dispatch: CallsDispatch) {}

  // ---- G09-02 呼叫 ----
  invite(params: InviteParams): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.invite, params);
  }

  accept(callId: string, device: string): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.accept, { call_id: callId, device });
  }

  reject(callId: string, device: string): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.reject, { call_id: callId, device });
  }

  cancel(callId: string): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.cancel, { call_id: callId });
  }

  end(callId: string): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.end, { call_id: callId });
  }

  sessionState(callId: string): Promise<ActionResponse<CallSessionStateData>> {
    return this.dispatch<CallSessionStateData>(CALL_ACTIONS.sessionState, { call_id: callId });
  }

  recordsList(limit = 50): Promise<ActionResponse<CallRecordsData>> {
    return this.dispatch<CallRecordsData>(CALL_ACTIONS.recordsList, { limit });
  }

  // ---- G09-03 媒体轨 / 设备 / TURN ----
  trackMute(params: TrackMuteParams): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.trackMute, params);
  }

  trackSwitch(params: TrackSwitchParams): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.trackSwitch, params);
  }

  camera(params: CameraParams): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.camera, params);
  }

  trackList(callId: string): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.trackList, { call_id: callId });
  }

  deviceList(): Promise<ActionResponse<DeviceListData>> {
    return this.dispatch<DeviceListData>(CALL_ACTIONS.deviceList, {});
  }

  deviceSelect(params: DeviceSelectParams): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.deviceSelect, params);
  }

  turnCredentials(params: TurnCredentialsParams): Promise<ActionResponse<TurnCredentialsData>> {
    return this.dispatch<TurnCredentialsData>(CALL_ACTIONS.turnCredentials, params);
  }

  // ---- G09-04 E2EE / 录制 ----
  e2eeStatus(): Promise<ActionResponse<E2eeStatusData>> {
    return this.dispatch<E2eeStatusData>(CALL_ACTIONS.e2eeStatus, {});
  }

  e2eeKeyRotate(callId: string, epoch?: number): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.e2eeKeyRotate, { call_id: callId, epoch });
  }

  recordingRequest(params: RecordingRequestParams): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.recordingRequest, params);
  }

  recordingConsent(params: RecordingConsentParams): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.recordingConsent, params);
  }

  recordingStop(recordingId: string): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.recordingStop, { recording_id: recordingId });
  }

  // ---- G09-05 直播观看 ----
  liveWatch(params: LiveWatchParams): Promise<ActionResponse<LiveWatchData>> {
    return this.dispatch<LiveWatchData>(CALL_ACTIONS.liveWatch, params);
  }

  liveLeave(params: LiveLeaveParams): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.liveLeave, params);
  }

  liveStop(streamId: string): Promise<ActionResponse<unknown>> {
    return this.dispatch(CALL_ACTIONS.liveStop, { stream_id: streamId });
  }
}
