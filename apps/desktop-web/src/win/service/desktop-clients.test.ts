import { describe, it, expect } from "vitest";
import { createCoreClient } from "./core-client";
import { createFakeCore, fail, domainError, ok } from "./test-utils";
import { createSecretClient } from "@service/secret";
import { createCallClient } from "@service/call";
import { createHistoryClient } from "@service/history";
import { createChannelClient } from "@service/channel";
import { createSecurityClient } from "@service/security";

function setup(route: (req: { action_id: string; params: Record<string, unknown>; idempotency_key?: string }) => unknown) {
  const fake = createFakeCore((req) => ok(route(req as never)));
  const client = createCoreClient({ core: fake.handle });
  return { fake, client };
}

describe("SecretClient", () => {
  it("status 解析服务端状态与策略", async () => {
    const { fake, client } = setup(() => ({
      conv_id: "d-a~b",
      enabled: true,
      ttl_ms: 60000,
      agreement: "prekey_bundle",
      identity_ready: true,
      source: "server",
      policy: { copy_disabled: true, content_e2ee: "olm_dm_prekey_bundle" },
    }));
    const s = await createSecretClient(client).status("d-a~b");
    expect(s.enabled).toBe(true);
    expect(s.ttlMs).toBe(60000);
    expect(s.identityReady).toBe(true);
    expect(s.policy.copyDisabled).toBe(true);
    expect(fake.calls[0].action_id).toBe("secret.session.status");
  });

  it("enable 发送 ttl 与幂等键，disable 返回清理计数", async () => {
    const { fake, client } = setup((req) =>
      req.action_id === "secret.session.enable"
        ? { conv_id: "d-a~b", enabled: true, ttl_ms: 30000, identity_ready: true }
        : { disabled: true, cleared_burns: 2 },
    );
    const sc = createSecretClient(client);
    const enabled = await sc.enable("d-a~b", 30000);
    expect(enabled.enabled).toBe(true);
    expect(enabled.source).toBe("server");
    expect(fake.calls[0].params).toEqual({ conv_id: "d-a~b", ttl_ms: 30000 });
    expect(fake.calls[0].idempotency_key).toBe("secret.session.enable:d-a~b:30000");
    const off = await sc.disable("d-a~b");
    expect(off).toEqual({ disabled: true, clearedBurns: 2 });
    expect(fake.calls[1].idempotency_key).toBe("secret.session.disable:d-a~b");
  });

  it("agree / burn / tick / exitClear 归一响应", async () => {
    const { client } = setup((req) => {
      if (req.action_id === "secret.session.agree") return { fingerprint: "fp", agreement: "prekey_bundle" };
      if (req.action_id === "secret.message.burn") return { burn_at_ms: 123, ttl_ms: 456 };
      if (req.action_id === "secret.message.tick") return { destroyed: [{ conv_id: "c", msg_id: "m" }] };
      return { cleared: true, burns: 3 };
    });
    const sc = createSecretClient(client);
    expect((await sc.agree("c")).fingerprint).toBe("fp");
    expect(await sc.burn("c", "m")).toEqual({ burnAtMs: 123, ttlMs: 456 });
    expect((await sc.tick(1000)).count).toBe(1);
    expect(await sc.exitClear()).toEqual({ cleared: true, burns: 3 });
  });
});

describe("CallClient", () => {
  it("state 归一参与者并保留主持人字段", async () => {
    const { client } = setup(() => ({
      conv_id: "g-1",
      live: true,
      host: "alice",
      locked: true,
      recording: false,
      participants: [{ user: "alice", role: "host", audio_muted: true, hand_raised: true, joined_at: 10 }],
    }));
    const room = await createCallClient(client).state("g-1");
    expect(room.live).toBe(true);
    expect(room.host).toBe("alice");
    expect(room.locked).toBe(true);
    expect(room.participants[0]).toMatchObject({ user: "alice", audioMuted: true, handRaised: true });
  });

  it("写操作带目标/参数与幂等键；livekit token 原样解析", async () => {
    const { fake, client } = setup((req) => {
      if (req.action_id === "call.livekit_token") {
        return { url: "ws://lk", token: "jwt", room: "r", identity: "alice", device: "dev", expires_at_ms: 99, engine: "livekit" };
      }
      if (req.action_id === "call.signal.take") return { signals: [{ sdp: "x" }] };
      if (req.action_id === "call.mute_all") return { affected: 3 };
      return {};
    });
    const cc = createCallClient(client);
    await cc.start("g-1");
    await cc.mute("g-1", "audio", true, "bob");
    const muted = await cc.muteAll("g-1", "video", false);
    expect(muted.affected).toBe(3);
    const token = await cc.livekitToken("g-1", "dev");
    expect(token.engine).toBe("livekit");
    expect(token.token).toBe("jwt");
    const signals = await cc.takeSignals("g-1");
    expect(signals.count).toBe(1);
    const muteCall = fake.calls.find((c) => c.action_id === "call.mute");
    expect(muteCall?.params).toEqual({ conv: "g-1", track: "audio", muted: true, target: "bob" });
    expect(muteCall?.idempotency_key).toContain("call.mute:g-1:");
  });
});

describe("HistoryClient", () => {
  it("会话内搜索传 conv_id/before_seq 并解析 hits", async () => {
    const { fake, client } = setup(() => ({
      conv_id: "d-a~b",
      query: "hi",
      items: [{ conv_id: "d-a~b", seq: 7, msg_id: "m7", sender: "alice", snippet: "hi there", sent_at_ms: 5 }],
      next_before_seq: 7,
      has_more: true,
    }));
    const hc = createHistoryClient(client);
    const page = await hc.search("d-a~b", "hi", { limit: 30, beforeSeq: 20 });
    expect(page.items[0]).toMatchObject({ seq: 7, sender: "alice", snippet: "hi there" });
    expect(page.hasMore).toBe(true);
    expect(page.nextBeforeSeq).toBe(7);
    expect(fake.calls[0].params).toEqual({ conv_id: "d-a~b", query: "hi", limit: 30, before_seq: 20 });
  });

  it("jump 返回目标索引；retentionSet 只带非空字段", async () => {
    const { fake, client } = setup((req) => {
      if (req.action_id === "messaging.history.jump") {
        return { target_seq: 3, target_index: 1, items: [{ conv_id: "c", seq: 3, msg_id: "m3", sender: "u", body: { text: "hi" } }] };
      }
      return { conv_id: "c", retention_days: 30, max_messages: 100, source: "conv" };
    });
    const hc = createHistoryClient(client);
    const win = await hc.jump("c", 3);
    expect(win.targetIndex).toBe(1);
    expect(win.items[0].body.text).toBe("hi");
    const policy = await hc.retentionSet("c", { retentionDays: 30 });
    expect(policy.retentionDays).toBe(30);
    expect(fake.calls[1].params).toEqual({ conv_id: "c", retention_days: 30 });
  });
});

describe("ChannelClient", () => {
  it("feed 解析 SQLite/PG 两种响应形状", async () => {
    const { fake, client } = setup((req) => {
      if (req.params.mode === "follow") {
        return { mode: "follow", items: [{ id: "v2", author_id: "b", media_id: "m2", caption: "pg", duration_ms: 1000, like_count: 1, comment_count: 2, published_at: 9 }], limit: 20, offset: 0 };
      }
      return { mode: "hot", items: [{ video_id: "v1", id: "v1", author_id: "a", media_id: "m1", caption: "sqlite", duration_ms: 2000, like_count: 3, comment_count: 4, published_at: 8 }], next_cursor: "c1", has_more: true, ranking: "hot" };
    });
    const cc = createChannelClient(client);
    const hot = await cc.feed("hot", null, 20);
    expect(hot.items[0]).toMatchObject({ id: "v1", caption: "sqlite", likeCount: 3 });
    expect(hot.nextCursor).toBe("c1");
    expect(hot.hasMore).toBe(true);
    const follow = await cc.feed("follow", null, 20);
    expect(follow.items[0].caption).toBe("pg");
    expect(follow.hasMore).toBe(false);
    expect(fake.calls[0].action_id).toBe("channel.feed");
  });

  it("like/follow/comment 参数与幂等键/评论解析", async () => {
    const { fake, client } = setup((req) => {
      if (req.action_id === "channel.like") return { liked: true, like_count: 5 };
      if (req.action_id === "channel.unfollow") return { following: false };
      if (req.action_id === "channel.comments") return { items: [{ id: "c1", video_id: "v1", author_id: "u", author_name: "U", text: "hi", created_at: 7 }], next_cursor: null, has_more: false };
      return { id: "c2", video_id: "v1", author_id: "me", author_name: "Me", text: "new", created_at: 8 };
    });
    const cc = createChannelClient(client);
    expect(await cc.like("v1")).toEqual({ liked: true, likeCount: 5 });
    expect(await cc.unfollow("a")).toEqual({ following: false });
    const page = await cc.comments("v1");
    expect(page.items[0]).toMatchObject({ id: "c1", authorName: "U", text: "hi" });
    const created = await cc.comment("v1", "new");
    expect(created.text).toBe("new");
    expect(fake.calls.find((c) => c.action_id === "channel.comment")?.params).toEqual({ video_id: "v1", text: "new" });
    expect(fake.calls.find((c) => c.action_id === "channel.follow")).toBeUndefined();
  });
});

describe("SecurityClient", () => {
  it("sessions 只取脱敏会话并忽略 push_devices 推送令牌；devices 解析数组", async () => {
    const { fake, client } = setup((req) => {
      if (req.action_id === "identity.session.list") {
        return {
          sessions: [{ sid: "s1", device_id: "d1", device_name: "Mac", ip: "1.2.3.4", created_at: 10, last_seen: 20, current: true }],
          push_devices: [{ platform: "ios", device_token: "must-not-enter-ui", last_seen: 30 }],
        };
      }
      return [{ device_id: "d1", platform: "macos", last_seen: 20, push_enabled: true, current: true }];
    });
    const sc = createSecurityClient(client);
    const page = await sc.sessions();
    expect(page.sessions).toEqual([
      { sid: "s1", deviceId: "d1", deviceName: "Mac", ip: "1.2.3.4", createdAt: 10, lastSeen: 20, current: true },
    ]);
    expect(JSON.stringify(page)).not.toContain("must-not-enter-ui");
    const devs = await sc.devices();
    expect(devs).toEqual([{ deviceId: "d1", platform: "macos", lastSeen: 20, pushEnabled: true, current: true }]);
    expect(fake.calls[0].action_id).toBe("identity.session.list");
    expect(fake.calls[1].action_id).toBe("identity.device.list");
  });

  it("revokeSession/revokeDevice 固定 step_up_purpose 并带幂等键", async () => {
    const { fake, client } = setup(() => ({}));
    const sc = createSecurityClient(client);
    await sc.revokeSession("s2");
    await sc.revokeDevice("d2");
    expect(fake.calls[0].action_id).toBe("identity.session.revoke");
    expect(fake.calls[0].params).toEqual({ sid: "s2", step_up_purpose: "device.revoke" });
    expect(fake.calls[0].idempotency_key).toBe("identity.session.revoke:s2");
    expect(fake.calls[1].action_id).toBe("identity.device.revoke");
    expect(fake.calls[1].params).toEqual({ device_id: "d2", step_up_purpose: "device.revoke" });
    expect(fake.calls[1].idempotency_key).toBe("identity.device.revoke:d2");
  });

  it("revokeOtherSessions 跳过当前会话并如实汇总失败", async () => {
    const fake = createFakeCore((req) => {
      if (req.action_id === "identity.session.list") {
        return ok({
          sessions: [
            { sid: "cur", device_id: "d0", current: true },
            { sid: "s2", device_id: "d2", current: false },
            { sid: "s3", device_id: "d3", current: false },
          ],
        });
      }
      if ((req.params as Record<string, unknown>).sid === "s3") return fail(domainError("FORBIDDEN", "step-up required"));
      return ok({});
    });
    const sc = createSecurityClient(createCoreClient({ core: fake.handle }));
    const res = await sc.revokeOtherSessions();
    expect(res.revoked).toBe(1);
    expect(res.failed).toHaveLength(1);
    expect(res.failed[0]).toMatchObject({ sid: "s3", message: "step-up required" });
    const revoked = fake.calls
      .filter((c) => c.action_id === "identity.session.revoke")
      .map((c) => (c.params as Record<string, unknown>).sid);
    expect(revoked).toEqual(["s2", "s3"]);
  });
});
