/**
 * 桌面语音气泡单测：
 *  - normalizeWaveform / formatDuration 纯逻辑；
 *  - 渲染 40 格波形与时长；
 *  - 元数据就绪后点击播放调用 HTMLAudioElement.play；
 *  - 下载失败显示错误并可重试。
 * 不依赖真实 Tauri/浏览器音频设备：media-api 与 Audio 均被 mock。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { VoiceMessageBubble, normalizeWaveform, formatDuration } from "./voice-bubble";
import type { ChatMessage } from "../../service";

vi.mock("./media-api", () => ({
  fetchMediaBlob: vi.fn(),
  describeError: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
import { fetchMediaBlob } from "./media-api";

function makeMsg(bodyOver: Partial<ChatMessage["body"]> = {}): ChatMessage {
  return {
    msg_id: "m1",
    conv_id: "c1",
    sender: { user_id: "u1", name: "我" },
    direction: "in",
    state: "SENT",
    created_at_ms: "0",
    body: {
      kind: "voice",
      media_id: "media-1",
      duration_ms: 3200,
      waveform: Array.from({ length: 40 }, (_, i) => i * 2),
      ...bodyOver,
    },
  } as ChatMessage;
}

class FakeAudio {
  static instances: FakeAudio[] = [];
  src = "";
  preload = "";
  currentTime = 0;
  duration = 1.5;
  paused = true;
  onloadedmetadata: (() => void) | null = null;
  onplay: (() => void) | null = null;
  onpause: (() => void) | null = null;
  onended: (() => void) | null = null;
  ontimeupdate: (() => void) | null = null;
  onerror: (() => void) | null = null;
  play = vi.fn(() => {
    this.paused = false;
    this.onplay?.();
    return Promise.resolve();
  });
  pause = vi.fn(() => {
    this.paused = true;
    this.onpause?.();
  });
  load() {}
  removeAttribute() {}
  constructor(src?: string) {
    this.src = src ?? "";
    FakeAudio.instances.push(this);
  }
}

describe("normalizeWaveform", () => {
  it("空/非数组返回空数组（渲染降级）", () => {
    expect(normalizeWaveform([])).toEqual([]);
    expect(normalizeWaveform(null)).toEqual([]);
    expect(normalizeWaveform("x")).toEqual([]);
  });

  it("补齐到 40 格并夹紧 0..100", () => {
    const w = normalizeWaveform([0, 50, 101, -3, 200]);
    expect(w).toHaveLength(40);
    expect(w[0]).toBe(0);
    expect(w[1]).toBe(50);
    expect(w[2]).toBe(100);
    expect(w[3]).toBe(0);
    expect(w[4]).toBe(100);
    expect(w.slice(5).every((v) => v === 0)).toBe(true);
  });
});

describe("formatDuration", () => {
  it("毫秒转 m:ss", () => {
    expect(formatDuration(0)).toBe("0:00");
    expect(formatDuration(3200)).toBe("0:03");
    expect(formatDuration(65_000)).toBe("1:05");
  });
});

describe("VoiceMessageBubble", () => {
  beforeEach(() => {
    FakeAudio.instances = [];
    vi.stubGlobal("Audio", FakeAudio);
    (fetchMediaBlob as unknown as ReturnType<typeof vi.fn>).mockResolvedValue({
      url: "blob:fake",
      mime: "audio/mp4",
      size: 10,
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.clearAllMocks();
  });

  it("渲染 40 格波形与服务端时长", async () => {
    render(<VoiceMessageBubble msg={makeMsg()} />);
    await waitFor(() => expect(FakeAudio.instances).toHaveLength(1));
    expect(document.querySelectorAll(".wx-c2-voice__bar")).toHaveLength(40);
    expect(screen.getByText("0:03")).toBeInTheDocument();
  });

  it("元数据就绪后点击播放调用 audio.play", async () => {
    render(<VoiceMessageBubble msg={makeMsg()} />);
    await waitFor(() => expect(FakeAudio.instances).toHaveLength(1));
    const audio = FakeAudio.instances[0];
    audio.onloadedmetadata?.();
    const playBtn = await screen.findByRole("button", { name: "播放语音" });
    fireEvent.click(playBtn);
    expect(audio.play).toHaveBeenCalledTimes(1);
  });

  it("下载失败显示错误并可重试", async () => {
    const fetchMock = fetchMediaBlob as unknown as ReturnType<typeof vi.fn>;
    fetchMock.mockRejectedValueOnce(new Error("MEDIA_NOT_FOUND"));
    render(<VoiceMessageBubble msg={makeMsg()} />);
    await screen.findByText(/MEDIA_NOT_FOUND/);
    const retry = screen.getByRole("button", { name: "重试" });
    fireEvent.click(retry);
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(2));
  });
});
