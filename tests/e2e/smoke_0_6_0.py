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
  5. 风控拒绝行为探测（基线现状刻画；Task3 #495 合入后收紧为显式 429）
  6. WS 断线重连 + 离线补发，重连后 HTTP 历史与脚本本地期望集合一致
  7. 退出登录后 token 立即失效（再拉会话列表 = 401；code=UNAUTHENTICATED 待 Task1）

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

# Task3 #495 未合入基线：风控诚实回执（429/code=send_rate_limited）尚未生效，
# 限流用例先做**探测式刻画**，合入后把下面的 PENDING 断言收紧。
PENDING_TASK3 = (
    "待 Task3 #495 合入后收紧：被风控拒绝必须显式 429 "
    "code=send_rate_limited + retry_after_ms + Retry-After 头，"
    "不得再出现 HTTP 200 accepted:true 但消息未落库的假成功。"
)
PENDING_TASK1 = (
    "待 Task1 #497 合入后收紧：401 响应体必须带确定性 code=UNAUTHENTICATED。"
)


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
    db_path = tmp_dir / "wxlike.db"
    media_dir = tmp_dir / "media"
    media_dir.mkdir(parents=True, exist_ok=True)
    admin_token = "smoke-admin-" + uuid.uuid4().hex
    env = os.environ.copy()
    env.update(
        {
            "WXLIKE_DB": str(db_path),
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


def case_rate_limit_probe(suite: Suite, client: Client, ctx: dict) -> None:
    """探测式用例：基线（Task3 未合）刻画现状；显式 429 出现时按诚实回执断言。"""
    dave = register_user(client, "smoke_d", "smoke-device-d")
    erin = register_user(client, "smoke_e", "smoke-device-e")
    befriend(client, dave, erin)
    conv = direct_conv_id(dave["user_id"], erin["user_id"])
    statuses: list[int] = []
    bodies: list[dict] = []
    for i in range(25):
        result = client.request(
            "POST",
            f"/api/conv/{conv}/send",
            body={"text": f"rate-probe-{i}", "idempotency_key": f"rate-{uuid.uuid4().hex}-{i}"},
            token=dave["token"],
        )
        statuses.append(result.status)
        bodies.append(result.body if isinstance(result.body, dict) else {})
        time.sleep(0.02)
    time.sleep(1.0)
    stored = history_ids(client, dave["token"], conv, limit=200)
    stored_ids = {m.get("msg_id") for m in stored}
    accepted_but_missing = sum(
        1
        for status, body in zip(statuses, bodies)
        if status == 200 and body.get("msg_id") and body["msg_id"] not in stored_ids
    )
    explicit_429 = [
        (status, body)
        for status, body in zip(statuses, bodies)
        if status == 429 or body.get("code") == "send_rate_limited"
    ]
    if any(status >= 500 for status in statuses):
        raise CaseFailure(f"rate probe triggered 5xx: {statuses}")
    if explicit_429:
        status, body = explicit_429[0]
        if not (body.get("retry_after_ms") or body.get("retry_after")):
            raise CaseFailure(f"429 without retry_after_ms: {body}")
        return f"EXPLICIT 429 observed ({len(explicit_429)}x), code={body.get('code')} retry_after={body.get('retry_after_ms')}"
    # 基线分支：Task3 未合，预期可能是 200 accepted:true 但静默未落库（假成功）。
    if stored and len(stored) > 25:
        raise CaseFailure(f"probe stored {len(stored)} rows for 25 sends")
    detail = (
        f"[BASELINE-CHARACTERIZATION] 25 sends -> 200x{statuses.count(200)}, "
        f"stored={len(stored)}, accepted-but-not-stored={accepted_but_missing}; "
        f"baseline may silently drop throttled frames. {PENDING_TASK3}"
    )
    return detail


def case_logout_invalidates_token(suite: Suite, client: Client, ctx: dict) -> None:
    carol = register_user(client, "smoke_c", "smoke-device-c")
    logout = client.request("POST", "/api/logout", token=carol["token"])
    if logout.status not in (200, 204):
        raise CaseFailure(f"logout -> {logout.status}, wanted 200/204: {logout.text[:200]}")
    listed = client.request("GET", "/api/conversations", token=carol["token"])
    if listed.status != 401:
        raise CaseFailure(f"token still valid after logout: /api/conversations -> {listed.status}")
    me = client.request("GET", "/api/me", token=carol["token"])
    if me.status != 401:
        raise CaseFailure(f"token still valid after logout: /api/me -> {me.status}")
    code = (listed.body or {}).get("code") if isinstance(listed.body, dict) else None
    return f"logout -> {logout.status}; conversations/me -> 401; body.code={code!r}. {PENDING_TASK1}"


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
        print(f"[smoke-0.6.0] real server started: {base_url} (db={tmp_dir}/wxlike.db)")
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
    suite.case("10 rate-limit behavior probe (baseline)", lambda: case_rate_limit_probe(suite, client, ctx))
    suite.case("11 logout invalidates token", lambda: case_logout_invalidates_token(suite, client, ctx))

    evidence = suite.evidence(
        extra={
            "started_server": started,
            "pending": {"task3_rate_limit_429": PENDING_TASK3, "task1_unauthenticated_code": PENDING_TASK1},
            "note": "case 10 is a baseline characterization probe until Task3 #495 merges; "
            "case 11 asserts 401 status now, code=UNAUTHENTICATED after Task1 #497.",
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
