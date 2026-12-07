/**
 * 第五轮：通话页 onResume 接线单测。
 * 用真实 shell/resume-registry（CallPanel 挂载即注册 "call-panel"），通过 notifyResume
 * 触发：
 * - 空闲（idle）会话直接跳过，绝不凭空发起 call.state；
 * - 活跃会话（connected）用当前 conv 调 call.state 并 applyState；
 * - resume 拉取失败在面板内 Banner 可见，不吞错。
 * applyState 的字段合并/不清空语义在 calls.test.tsx 的会话级用例覆盖。
 */
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CallPanel } from "./CallPanel";
import { CallSession } from "./session";
import type { CallPorts, CallState } from "./model";
import { setPlatform, webPlatform } from "../../lib/platform";
import { __resetResumeRegistryForTests, notifyResume } from "../../shell/resume-registry";

// jsdom 没有 MediaStream / RTCPeerConnection，用最小桩把会话驱动到 connected。
class FakeTrack {
  enabled = true;
  stopped = false;
  stopCount = 0;
  constructor(readonly kind: "audio" | "video") {}
  stop(): void {
    this.stopped = true;
    this.stopCount += 1;
  }
}

class FakeMediaStream {
  constructor(private tracks: FakeTrack[]) {}
  getAudioTracks(): FakeTrack[] {
    return this.tracks.filter((t) => t.kind === "audio");
  }
  getVideoTracks(): FakeTrack[] {
    return this.tracks.filter((t) => t.kind === "video");
  }
  getTracks(): FakeTrack[] {
    return this.tracks;
  }
}

class FakePeer {
  localDescription: RTCSessionDescriptionInit | null = null;
  currentRemoteDescription: RTCSessionDescriptionInit | null = null;
  closed = false;
  addedTracks: FakeTrack[] = [];
  async createOffer(): Promise<RTCSessionDescriptionInit> {
    return { type: "offer", sdp: "offer-sdp" };
  }
  async setLocalDescription(desc: RTCSessionDescriptionInit): Promise<void> {
    this.localDescription = desc;
  }
  async setRemoteDescription(desc: RTCSessionDescriptionInit): Promise<void> {
    this.currentRemoteDescription = desc;
  }
  async addIceCandidate(): Promise<void> {}
  addTrack(track: FakeTrack): void {
    this.addedTracks.push(track);
  }
  close(): void {
    this.closed = true;
  }
}

(globalThis as unknown as { MediaStream?: unknown }).MediaStream = FakeMediaStream;
(globalThis as unknown as { RTCPeerConnection?: unknown }).RTCPeerConnection = FakePeer;

function makePorts(state: CallPorts["state"]): CallPorts {
  return {
    state,
    start: vi.fn(async () => undefined),
    join: vi.fn(async () => undefined),
    leave: vi.fn(async () => undefined),
    mute: vi.fn(async () => undefined),
    muteAll: vi.fn(async () => undefined),
    lock: vi.fn(async () => undefined),
    setRecording: vi.fn(async () => undefined),
    raiseHand: vi.fn(async () => undefined),
    kick: vi.fn(async () => undefined),
    postSignal: vi.fn(async () => undefined),
    takeSignals: vi.fn(async () => []),
  };
}

function stubPlatform(): void {
  const audio = new FakeTrack("audio");
  const video = new FakeTrack("video");
  setPlatform({
    copyText: async () => true,
    openExternal: () => undefined,
    saveBlob: () => undefined,
    media: async (kind) =>
      (kind === "microphone" ? new FakeMediaStream([audio]) : new FakeMediaStream([video])) as unknown as MediaStream,
  });
}

async function dialToConnected(): Promise<void> {
  fireEvent.click(screen.getByRole("button", { name: "发起通话" }));
  await waitFor(() => expect(screen.getByText(/已接通/)).toBeInTheDocument());
}

beforeEach(() => {
  stubPlatform();
});

afterEach(() => {
  cleanup();
  __resetResumeRegistryForTests();
  vi.restoreAllMocks();
  setPlatform(webPlatform);
});

describe("CallPanel — onResume（call-panel）", () => {
  it("空闲会话：resume 不调用 call.state，不凭空发起通话", async () => {
    const stateSpy = vi.fn(async () => ({ conv: "c1", state: "active", participants: [] }));
    render(<CallPanel conv="c1" ports={makePorts(stateSpy)} />);
    expect(screen.getByTestId("call-idle")).toBeInTheDocument();

    await notifyResume({ refetch: ["call.state"], reason: "stream_reset" });

    expect(stateSpy).not.toHaveBeenCalled();
  });

  it("活跃会话：resume 用当前 conv 调 call.state 并 applyState", async () => {
    const remote: CallState = {
      conv: "c1",
      state: "active",
      recording: true,
      participants: [{ user: "u1", audio_muted: true, hand_raised: true }],
    };
    const stateSpy = vi.fn(async () => remote);
    const applySpy = vi.spyOn(CallSession.prototype, "applyState");

    render(<CallPanel conv="c1" ports={makePorts(stateSpy)} />);
    await dialToConnected();

    await act(async () => {
      await notifyResume({ refetch: ["call.state"], reason: "stream_reset" });
    });

    expect(stateSpy).toHaveBeenCalledTimes(1);
    expect(stateSpy).toHaveBeenCalledWith("c1");
    expect(applySpy).toHaveBeenCalledTimes(1);
    expect(applySpy.mock.calls[0]?.[0]).toEqual(remote);
  });

  it("活跃会话 resume 失败：面板内错误 Banner 可见，不吞错", async () => {
    const stateSpy = vi.fn(async () => {
      throw new Error("network down");
    });
    render(<CallPanel conv="c1" ports={makePorts(stateSpy)} />);
    await dialToConnected();

    await act(async () => {
      await notifyResume({ refetch: ["call.state"], reason: "stream_reset" });
    });

    expect(await screen.findByText(/network down/)).toBeInTheDocument();
  });
});
