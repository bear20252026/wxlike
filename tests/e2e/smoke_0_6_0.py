#!/usr/bin/env python3
"""wxlike 0.6.0 真实端到端冒烟：起真实 wxlike-server 进程 + 真实 HTTP/WS 客户端。

与 tests/e2e/run.py（纯 HTTP 服务端套件）互补，本脚本覆盖 0.6.0 主链路的
**客户端↔服务端联调**，断言全部落在可观测事实上（历史条数 / seq 集合 /
msg_id 唯一 / WS 实际收到的帧 / 错误码与状态码 / 登出后 token 失效），
不看 HTTP 200 就当成功。

覆盖链路：
  1. 注册/登录 → 会话列表
  2. 单聊发文本 + 幂等键重发（同键不得产生第二条）
  3. 拉历史：seq 连续、无洞、无重、msg_id 唯一
  4. 实时推送：bob 的真实 WS 连接收到 alice 经 HTTP 发出的同一条消息
  5. 风控超阈值必须诚实拒绝：显式 429 + 顶层 code=send_rate_limited + 正 retry_after_ms，
     绝不允许 200 accepted:true 却静默丢消息（旧的基线宽容分支已删除）
  6. WS 断线重连 + 离线补发，重连后 HTTP 历史与脚本本地期望集合一致
  7. 退出登录后 token 立即失效：/api/conversations 回纯文本 401、/api/me 回 JSON 401，
     均按服务端真实信封字段精确断言（不做子串宽松匹配）

可复跑（在 worktree 根目录）：
    CARGO_TARGET_DIR=/home/user/.cache/p3t6-target \\
    TMPDIR=/home/user/.cache/p3t6-tmp \\
    python3 tests/e2e/smoke_0_6_0.py \\
      --evidence-dir tests/e2e/evidence-0.6.0

也可附加到已运行的 server（不起进程）：
    python3 tests/e2e/smoke_0_6_0.py --base-url http://127.0.0.1:18099

退出码：0=全部用例通过（含基线刻画用例）；1=有用例失败；2=环境 BLOCKED
（二进制缺失 / server 起不来，会打印 server.log 尾部）。
"""

from __future__ import annotations

import argparse
import json
import os
import socket
import subprocess
import sys
import tempfile
import time
import urllib.parse
import uuid
from pathlib import Path
from typing import Any

from harness import (
    CaseFailure,
    Client,
    Suite,
    make_name,
    password,
    wait_http,
    write_evidence,
)
from ws_client import MiniWS

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_BIN = ROOT / "target" / "debug" / "wxlike-server"

# --------------------------------------------------------------------------- #
# 进程 / 端口 / 临时目录
# --------------------------------------------------------------------------- #

def free_tcp_port() -> int:
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def free_udp_port() -> int:
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def start_server(bin_path: Path, evidence_dir: Path):
    http_port = free_tcp_port()
    quic_port = free_udp_port()
    tmp_dir = Path(tempfile.mkdtemp(prefix="wxlike-smoke-060-"))
    media_dir = tmp_dir / "media"
    media_dir.mkdir(parents=True, exist_ok=True)
    admin_token = "smoke-admin-" + uuid.uuid4().hex
    pg_url = os.environ.get("WXLIKE_PG_URL") or os.environ.get("WXLIKE_TEST_PG_URL")
    if not pg_url:
        raise SystemExit(
            "WXLIKE_PG_URL/WXLIKE_TEST_PG_URL 未设置：full-stack 已 PG-only，拒绝回退 SQLite"
        )
    env = os.environ.copy()
    env.update(
        {
            "WXLIKE_STORAGE": "postgres",
            "WXLIKE_PG_URL": pg_url,
            "WXLIKE_TEST_PG_URL": pg_url,
            "WXLIKE_PG_PARTIAL_OPT_IN": "1",
            "WXLIKE_ALLOW_NONPERSISTENT_CONTENT": "1",
            "WXLIKE_MEDIA_DIR": str(media_dir),
            "WXLIKE_HTTP": f"127.0.0.1:{http_port}",
            "WXLIKE_QUIC": f"127.0.0.1:{quic_port}",
            "WXLIKE_MQ": "memory",
            "WXLIKE_DEV_INSECURE": "1",
            "WXLIKE_DEV_FAUCET": "1",
            "WXLIKE_ADMIN_TOKEN": admin_token,
            "WXLIKE_LIVE_INGEST_SECRET": "smoke-ingest-" + uuid.uuid4().hex,
        }
    )
    log_path = tmp_dir / "server.log"
    log_file = log_path.open("wb")
    proc = subprocess.Popen(
        [str(bin_path)], cwd=str(ROOT), env=env, stdout=log_file, stderr=subprocess.STDOUT
    )
    base_url = f"http://127.0.0.1:{http_port}"
    try:
        wait_http(base_url, timeout=60)
    except SystemExit:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
        log_file.close()
        tail = log_path.read_text(encoding="utf-8", errors="replace")[-4000:]
        raise RuntimeError(f"server did not become healthy; log tail:\n{tail}")
    return proc, base_url, tmp_dir, log_path, admin_token, http_port


def stop_server(proc: subprocess.Popen | None) -> None:
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=5)


# --------------------------------------------------------------------------- #
# 业务辅助
# --------------------------------------------------------------------------- #

def register_user(client: Client, prefix: str, device: str) -> dict[str, Any]:
    name = make_name(prefix)
    pw = password()
    reply = client.register(name, pw, device, device)
    return {
        "name": name,
        "pw": pw,
        "user_id": reply["user_id"],
        "token": reply["token"],
    }


def direct_conv_id(a_uid: str, b_uid: str) -> str:
    first, second = sorted([a_uid, b_uid])
    return f"d-{first}~{second}"


def befriend(client: Client, alice: dict, bob: dict) -> None:
    created = client.expect(
        "POST",
        "/api/friends/requests",
        201,
        body={"to_user_id": bob["user_id"], "message": "smoke-0.6.0"},
        token=alice["token"],
    )
    request_id = (created.body or {}).get("id")
    if not request_id:
        raise CaseFailure(f"friend request reply lacks id: {created.body}")
    incoming = client.expect(
        "GET", "/api/friends/requests/incoming", 200, token=bob["token"]
    )
    if not any(row.get("id") == request_id for row in (incoming.body or [])):
        raise CaseFailure("friend request missing from bob incoming list")
    client.expect(
        "POST", f"/api/friends/requests/{request_id}/accept", 200, token=bob["token"]
    )


def history_ids(client: Client, token: str, conv: str, limit: int = 200) -> list[dict]:
    return client.history(token, conv, limit=limit)


# --------------------------------------------------------------------------- #
# 用例
# --------------------------------------------------------------------------- #

def case_health(suite: Suite, client: Client, ctx: dict) -> None:
    result = client.expect("GET", "/health", 200)
    body = result.body or {}
    if body.get("ok") is not True or body.get("service") != "wxlike-server":
        raise CaseFailure(f"unexpected health payload: {body}")
    ctx["server_version"] = body.get("version")
    return f"version={body.get('version')}"


def case_register_and_empty_conversations(suite: Suite, client: Client, ctx: dict) -> None:
    alice = register_user(client, "smoke_a", "smoke-device-a")
    bob = register_user(client, "smoke_b", "smoke-device-b")
    ctx["alice"] = alice
    ctx["bob"] = bob
    listed = client.expect("GET", "/api/conversations", 200, token=alice["token"])
    convs = (listed.body or {}).get("conversations")
    if not isinstance(convs, list):
        raise CaseFailure(f"conversations not a list: {listed.body}")
    if convs:
        raise CaseFailure(f"fresh user should have zero conversations, got {convs}")
    return f"alice={alice['user_id']} bob={bob['user_id']}; conversations=0"


def case_login_second_device(suite: Suite, client: Client, ctx: dict) -> None:
    alice = ctx["alice"]
    second = client.login(alice["name"], alice["pw"], "smoke-device-a2")
    me = client.expect("GET", "/api/me", 200, token=second["token"])
    if (me.body or {}).get("user_id") != alice["user_id"]:
        raise CaseFailure(f"login identity mismatch: {me.body}")
    alice["token"] = second["token"]
    return "second-device login token works on /api/me"


def case_friends(suite: Suite, client: Client, ctx: dict) -> None:
    alice, bob = ctx["alice"], ctx["bob"]
    befriend(client, alice, bob)
    friends = client.expect("GET", "/api/friends", 200, token=alice["token"])
    ids = {row.get("friend_id") for row in (friends.body or [])}
    if bob["user_id"] not in ids:
        raise CaseFailure(f"bob missing from alice friends: {ids}")
    ctx["conv"] = direct_conv_id(alice["user_id"], bob["user_id"])
    return f"friends={len(ids)} conv={ctx['conv']}"


def case_idempotent_send(suite: Suite, client: Client, ctx: dict) -> None:
    alice, conv = ctx["alice"], ctx["conv"]
    key = "smoke-idem-" + uuid.uuid4().hex
    first = client.send(alice["token"], conv, "0.6.0 idempotent hello", key)
    if not first.get("msg_id") or not first.get("accepted"):
        raise CaseFailure(f"send reply missing msg_id/accepted: {first}")
    replay = client.send(alice["token"], conv, "0.6.0 idempotent hello", key)
    if replay.get("msg_id") != first["msg_id"]:
        raise CaseFailure(
            f"same key replay produced {replay.get('msg_id')} != {first['msg_id']}"
        )
    rows = [
        m
        for m in history_ids(client, alice["token"], conv)
        if m.get("msg_id") == first["msg_id"]
    ]
    if len(rows) != 1:
        raise CaseFailure(f"idempotent send stored {len(rows)} rows for one msg_id")
    if rows[0].get("text") != "0.6.0 idempotent hello":
        raise CaseFailure(f"stored text mismatch: {rows[0].get('text')!r}")
    ctx.setdefault("sent_ids", []).append(first["msg_id"])
    return f"msg_id={first['msg_id']} replay identical, exactly 1 stored row"


def case_history_seq_contiguous(suite: Suite, client: Client, ctx: dict) -> None:
    alice, conv = ctx["alice"], ctx["conv"]
    for i in range(5):
        sent = client.send(
            alice["token"], conv, f"seq-batch-{i}", "smoke-seq-" + uuid.uuid4().hex
        )
        ctx.setdefault("sent_ids", []).append(sent["msg_id"])
    messages = history_ids(client, alice["token"], conv)
    seqs = [m.get("seq") for m in messages]
    if any(s is None for s in seqs):
        raise CaseFailure(f"history message missing seq: {messages}")
    if len(set(seqs)) != len(seqs):
        dupes = [s for s in seqs if seqs.count(s) > 1]
        raise CaseFailure(f"duplicate seq in history: {sorted(set(dupes))}")
    ordered = sorted(seqs)
    if ordered != list(range(ordered[0], ordered[-1] + 1)):
        raise CaseFailure(f"seq hole detected: {ordered}")
    msg_ids = [m.get("msg_id") for m in messages]
    if len(set(msg_ids)) != len(msg_ids):
        raise CaseFailure("duplicate msg_id in history")
    return f"{len(messages)} messages, seq {ordered[0]}..{ordered[-1]} contiguous, msg_id unique"


def case_conversations_list(suite: Suite, client: Client, ctx: dict) -> None:
    alice, conv = ctx["alice"], ctx["conv"]
    listed = client.expect("GET", "/api/conversations", 200, token=alice["token"])
    convs = (listed.body or {}).get("conversations") or []
    match = next((c for c in convs if c.get("conv_id") == conv), None)
    if match is None:
        raise CaseFailure(f"direct conv {conv} absent from conversations list: {convs}")
    if match.get("last_seq", 0) < 6:
        raise CaseFailure(f"last_seq {match.get('last_seq')} < 6 after 6 sends")
    return f"conv listed, last_seq={match.get('last_seq')}, preview={match.get('preview')!r}"


def case_ws_realtime_push(suite: Suite, client: Client, ctx: dict, http_port: int) -> None:
    bob, conv = ctx["bob"], ctx["conv"]
    ws = MiniWS("127.0.0.1", http_port, "/ws", timeout=10)
    ws.send_hello(bob["token"])
    ack_uid = ws.wait_hello_ack(timeout=10)
    if ack_uid != bob["user_id"]:
        ws.close()
        raise CaseFailure(f"WS HelloAck identity {ack_uid!r} != {bob['user_id']!r}")
    sent = client.send(
        ctx["alice"]["token"], conv, "ws realtime push", "smoke-ws-" + uuid.uuid4().hex
    )
    msg_id = sent["msg_id"]
    ws.wait_for_msg_id(msg_id, timeout=12)
    ctx["bob_ws"] = ws
    ctx.setdefault("sent_ids", []).append(msg_id)
    return f"WS HelloAck uid={ack_uid}; pushed msg_id={msg_id} over real socket"


def case_ws_reconnect_history_consistent(
    suite: Suite, client: Client, ctx: dict, http_port: int
) -> None:
    bob, conv = ctx["bob"], ctx["conv"]
    old_ws = ctx.get("bob_ws")
    if old_ws is not None:
        old_ws.close()
    time.sleep(0.5)  # 等 hub 把旧连接标记离线，之后的消息进入离线停放
    offline_ids: list[str] = []
    for i in range(2):
        sent = client.send(
            ctx["alice"]["token"],
            conv,
            f"offline-parked-{i}",
            "smoke-off-" + uuid.uuid4().hex,
        )
        offline_ids.append(sent["msg_id"])
        ctx.setdefault("sent_ids", []).append(sent["msg_id"])
    time.sleep(0.5)
    ws2 = MiniWS("127.0.0.1", http_port, "/ws", timeout=10)
    ws2.send_hello(bob["token"])
    ws2.wait_hello_ack(timeout=10)
    for msg_id in offline_ids:
        ws2.wait_for_msg_id(msg_id, timeout=12)  # 重连后离线帧补发
    ws2.close()

    bob_history = history_ids(client, bob["token"], conv)
    server_ids = {m.get("msg_id") for m in bob_history}
    local_expected = set(ctx.get("sent_ids", []))
    missing = local_expected - server_ids
    if missing:
        raise CaseFailure(f"local sent ids missing from bob history after reconnect: {missing}")
    seqs = sorted(m.get("seq") for m in bob_history)
    if seqs != list(range(seqs[0], seqs[-1] + 1)):
        raise CaseFailure(f"bob history seq hole after reconnect: {seqs}")
    return (
        f"reconnected WS flushed {len(offline_ids)} parked frames; "
        f"bob history {len(bob_history)} rows matches local {len(local_expected)} sent ids"
    )


def case_rate_limit_enforced(suite: Suite, client: Client, ctx: dict) -> None:
    """风控超阈值必须诚实拒绝：至少一次 429 + code=send_rate_limited + 正 retry_after_ms。

    旧的「200 accepted:true 但消息静默未落库也算 PASS」宽容分支已删除：这里对每一次
    发送做严格分类，只允许「200 accepted:true 且带 msg_id」或「429 accepted:false
    code=send_rate_limited 且 retry_after_ms 为正整数」两种结果，其余一律失败；
    被拒帧绝不落库，HTTP 历史条数必须恰好等于接受条数。
    """
    dave = register_user(client, "smoke_d", "smoke-device-d")
    erin = register_user(client, "smoke_e", "smoke-device-e")
    befriend(client, dave, erin)
    conv = direct_conv_id(dave["user_id"], erin["user_id"])

    # 默认 send_throttle_at=20 / 10s 窗口；连发 40 条确保越过阈值（本机/CI localhost 足够快）。
    send_count = 40
    statuses: list[int] = []
    bodies: list[dict] = []
    for i in range(send_count):
        result = client.request(
            "POST",
            f"/api/conv/{conv}/send",
            body={"text": f"rate-enforced-{i}", "idempotency_key": f"rate-{uuid.uuid4().hex}-{i}"},
            token=dave["token"],
        )
        statuses.append(result.status)
        bodies.append(result.body if isinstance(result.body, dict) else {})
        time.sleep(0.01)

    accepted = 0
    limited = 0
    first_retry_after_ms: int | None = None
    for status, body in zip(statuses, bodies):
        if status == 200 and body.get("accepted") is True and body.get("msg_id"):
            accepted += 1
        elif (
            status == 429
            and body.get("accepted") is False
            and body.get("code") == "send_rate_limited"
        ):
            retry_after_ms = body.get("retry_after_ms")
            if not isinstance(retry_after_ms, int) or retry_after_ms <= 0:
                raise CaseFailure(f"429 必须带正整数 retry_after_ms，实际: {body}")
            limited += 1
            if first_retry_after_ms is None:
                first_retry_after_ms = retry_after_ms
        else:
            raise CaseFailure(
                f"发送结果既非 200/accepted:true 也非 429/send_rate_limited: "
                f"status={status} body={body}"
            )

    if limited == 0:
        raise CaseFailure(
            f"{send_count} 次发送未触发任何 429（statuses={statuses}）；"
            "风控阈值未生效，不允许保留宽容分支"
        )

    time.sleep(0.5)
    stored = history_ids(client, dave["token"], conv, limit=200)
    if len(stored) != accepted:
        raise CaseFailure(
            f"HTTP 历史落库 {len(stored)} 条 != 接受 {accepted} 条；"
            "被风控拒绝的帧不得落库，也不得出现 accepted:true 但未落库的假成功"
        )
    return (
        f"{send_count} sends: accepted={accepted}, 429={limited}, "
        f"first retry_after_ms={first_retry_after_ms}, stored={len(stored)}"
    )


def case_logout_invalidates_token(suite: Suite, client: Client, ctx: dict) -> None:
    carol = register_user(client, "smoke_c", "smoke-device-c")
    logout = client.request("POST", "/api/logout", token=carol["token"])
    if logout.status != 204:
        raise CaseFailure(f"logout -> {logout.status}, wanted 204: {logout.text[:200]}")

    # /api/conversations 走 history 面的 HistoryAuth，拒绝形状是纯文本
    # (StatusCode::UNAUTHORIZED, "invalid or expired token")，不是 JSON 信封。
    listed = client.request("GET", "/api/conversations", token=carol["token"])
    if listed.status != 401:
        raise CaseFailure(f"token still valid after logout: /api/conversations -> {listed.status}")
    if listed.body is not None:
        raise CaseFailure(
            f"/api/conversations 401 应为纯文本信封，却被解析成 JSON: {listed.body}"
        )
    if "text/plain" not in listed.headers.get("content-type", ""):
        raise CaseFailure(f"/api/conversations 401 content-type 非 text/plain: {listed.headers}")
    if listed.text.strip() != "invalid or expired token":
        raise CaseFailure(f"/api/conversations 401 文本与服务端契约不符: {listed.text!r}")

    # /api/me 走 platform 的 Authed 提取器，拒绝形状是 ApiError JSON：
    # {"error": "invalid or expired token"}（Authed 用 ApiError::new，不带 code 键）。
    me = client.request("GET", "/api/me", token=carol["token"])
    if me.status != 401:
        raise CaseFailure(f"token still valid after logout: /api/me -> {me.status}")
    me_body = me.body if isinstance(me.body, dict) else None
    if me_body is None or me_body.get("error") != "invalid or expired token":
        raise CaseFailure(f"/api/me 401 JSON 信封不符: status={me.status} body={me.text[:200]}")
    if "application/json" not in me.headers.get("content-type", ""):
        raise CaseFailure(f"/api/me 401 content-type 非 application/json: {me.headers}")

    return (
        "logout -> 204; conversations -> 401 text/plain 'invalid or expired token'; "
        "me -> 401 JSON error='invalid or expired token'"
    )


# --------------------------------------------------------------------------- #
# 主流程
# --------------------------------------------------------------------------- #

def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base-url", default="", help="attach to an already-running server")
    parser.add_argument("--server-bin", default="", help="path to wxlike-server binary")
    parser.add_argument("--evidence-dir", type=Path, default=ROOT / "tests/e2e/evidence-0.6.0")
    parser.add_argument("--admin-token", default="")
    parser.add_argument("--timeout", type=float, default=10.0)
    parser.add_argument("--keep-server", action="store_true", help="do not stop the started server")
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    args.evidence_dir.mkdir(parents=True, exist_ok=True)
    started: dict[str, Any] = {}
    proc: subprocess.Popen | None = None
    http_port = 0

    if args.base_url:
        base_url = args.base_url.rstrip("/")
        parsed = urllib.parse.urlparse(base_url)
        http_port = parsed.port or (443 if parsed.scheme == "https" else 80)
        print(f"[smoke-0.6.0] attaching to {base_url}")
    else:
        bin_path = Path(args.server_bin or os.environ.get("WXLIKE_SERVER_BIN", str(DEFAULT_BIN)))
        if not bin_path.is_file():
            print(
                f"[BLOCKED] server binary not found: {bin_path}\n"
                "build it first: CARGO_TARGET_DIR=/home/user/.cache/p3t6-target "
                "TMPDIR=/home/user/.cache/p3t6-tmp cargo build -p wxlike-server",
                file=sys.stderr,
            )
            return 2
        try:
            proc, base_url, tmp_dir, log_path, admin_token, http_port = start_server(
                bin_path, args.evidence_dir
            )
        except RuntimeError as exc:
            print(f"[BLOCKED] {exc}", file=sys.stderr)
            return 2
        started = {"tmp_dir": str(tmp_dir), "server_log": str(log_path), "http_port": http_port}
        print(f"[smoke-0.6.0] real server started: {base_url} (postgres)")
        args.admin_token = admin_token

    suite = Suite("smoke-0.6.0", base_url, admin_token=args.admin_token, timeout=args.timeout)
    client = suite.client()
    ctx: dict[str, Any] = {}

    suite.case("01 health", lambda: case_health(suite, client, ctx))
    suite.case("02 register + empty conversations", lambda: case_register_and_empty_conversations(suite, client, ctx))
    suite.case("03 login second device", lambda: case_login_second_device(suite, client, ctx))
    suite.case("04 friend request/accept", lambda: case_friends(suite, client, ctx))
    suite.case("05 send text + idempotent replay", lambda: case_idempotent_send(suite, client, ctx))
    suite.case("06 history seq contiguous/unique", lambda: case_history_seq_contiguous(suite, client, ctx))
    suite.case("07 conversations list shows direct conv", lambda: case_conversations_list(suite, client, ctx))
    suite.case("08 WS realtime push same msg", lambda: case_ws_realtime_push(suite, client, ctx, http_port))
    suite.case("09 WS reconnect parked + history consistent", lambda: case_ws_reconnect_history_consistent(suite, client, ctx, http_port))
    suite.case("10 rate-limit over-threshold returns 429 + retry_after_ms", lambda: case_rate_limit_enforced(suite, client, ctx))
    suite.case("11 logout invalidates token (real 401 envelopes)", lambda: case_logout_invalidates_token(suite, client, ctx))

    evidence = suite.evidence(
        extra={
            "started_server": started,
            "note": "case 10 strictly asserts 429/send_rate_limited/retry_after_ms and no "
            "silent drop; case 11 asserts the real 401 envelopes: text/plain for "
            "/api/conversations and JSON {error} for /api/me.",
        }
    )
    evidence_path = args.evidence_dir / "smoke-0.6.0.json"
    write_evidence(evidence_path, evidence)
    print(f"-> evidence: {evidence_path}")

    if proc is not None and not args.keep_server:
        stop_server(proc)
        print(f"[smoke-0.6.0] server stopped; temp dir kept at {started.get('tmp_dir')}")

    passed = sum(1 for c in suite.cases if c["status"] == "pass")
    failed = sum(1 for c in suite.cases if c["status"] == "fail")
    blocked = sum(1 for c in suite.cases if c["status"] == "blocked")
    print(f"[smoke-0.6.0] summary: {passed} pass / {failed} fail / {blocked} blocked")
    return 0 if suite.ok() else 1


if __name__ == "__main__":
    raise SystemExit(main())
