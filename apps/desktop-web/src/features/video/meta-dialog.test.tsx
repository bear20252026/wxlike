/**
 * 第八轮：video.meta 播放信息弹窗最小单测。
 * 真实 resume-registry：弹窗挂载即注册 "video-meta"，notifyResume 后复用同一个
 * loadMeta 重拉；只展示 VideoMeta 实际返回字段；失败在弹窗内可见且不渲染正文。
 */
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { VideoMetaDialog } from "./VideoMetaDialog";
import type { VideoFeedItem, VideoMeta, VideoPorts } from "./model";
import { __resetResumeRegistryForTests, notifyResume } from "../../shell/resume-registry";

const video: VideoFeedItem = {
  video_id: "v-9",
  author: "user-b",
  author_name: "阿白",
  title: "夏日海边",
  published_at: 1_700_000_000_000,
};

const meta: VideoMeta = {
  video_id: "v-9",
  source_size: 1_234_567,
  duration_ms: 8_000,
  width: 1920,
  height: 1080,
  video_codec: "h264",
  audio_codec: "aac",
  renditions: [{ height: 1080, width: 1920, bandwidth: 2_000_000 }],
};

afterEach(() => {
  cleanup();
  __resetResumeRegistryForTests();
  vi.restoreAllMocks();
});

describe("VideoMetaDialog — video.meta 入口与 resume", () => {
  it("打开即按 video_id 拉取并展示真实字段；resume 重拉", async () => {
    const metaSpy = vi.fn(async () => meta);
    const ports = { meta: metaSpy } as unknown as VideoPorts;
    render(<VideoMetaDialog ports={ports} video={video} onClose={() => undefined} />);

    await waitFor(() => expect(screen.getByTestId("video-meta-body")).toBeInTheDocument());
    expect(metaSpy).toHaveBeenCalledWith("v-9");
    const body = screen.getByTestId("video-meta-body");
    expect(body).toHaveTextContent("0:08");
    expect(body).toHaveTextContent("1920×1080");
    expect(body).toHaveTextContent("1.2 MB");
    expect(body).toHaveTextContent("h264");
    expect(body).toHaveTextContent("aac");
    expect(screen.getByTestId("video-meta-rendition")).toHaveTextContent("1080p · 2000kbps");

    await act(async () => {
      await notifyResume({ refetch: ["video.meta"], reason: "stream_reset" });
    });
    expect(metaSpy).toHaveBeenCalledTimes(2);
    expect(metaSpy).toHaveBeenLastCalledWith("v-9");
  });

  it("拉取失败：弹窗内错误可见，不渲染 meta 正文", async () => {
    const metaSpy = vi.fn(async () => {
      throw new Error("video.meta 未开通");
    });
    const ports = { meta: metaSpy } as unknown as VideoPorts;
    render(<VideoMetaDialog ports={ports} video={video} onClose={() => undefined} />);

    expect(await screen.findByRole("alert")).toHaveTextContent("video.meta 未开通");
    expect(screen.queryByTestId("video-meta-body")).not.toBeInTheDocument();
  });
});
