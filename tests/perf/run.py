#!/usr/bin/env python3
"""Capacity check with measured latency, throughput and error rate.

Starts a real server against a real PostgreSQL instance, drives concurrent sends, and
fails when the recorded percentiles exceed the checked-in budgets. Evidence
contains the observed numbers, so a budget change must be justified by data.

流量模型（2026-12 修正，PR #495）：

改前这条用例把 400 条消息发到直聊会话 ``d-<alice>~<bob>``，而 alice/bob 只是
两个注册用户、**不是好友**。hub 闸门的投递策略在 ``apply_delivery_policy`` 里
逐收件人查 ``direct_allowed``，全部不通过 → 帧被 ``PolicyOutcome::Drop`` 静默丢弃；
但旧闸门把 Drop 折叠成 ``Ok(None)``，HTTP 仍回 ``200 accepted:true`` 并带一个
**伪造的 msg_id**。于是 error_rate=0、unique_msg_ids=400 的「通过」是假的——
400 条一条都没入库。本轮闸门拒绝已类型化传播（403 send_policy_denied /
429 send_rate_limited），假成功被照出，因此压测流量必须改成策略允许的真实场景：

* 用 ``POST /api/groups`` 建一个群，alice、bob 与发送者池都是成员，发送目标是
  该群会话（群帧只过禁言裁决，成员扇出真实落库）；
* 发送者池均摊流量：Send 风控按 user_id 计 20 条/10s（``crates/limits``
  ``send_throttle_at=20``，且 check 把本次尝试计入，串行实际放行 19 条），
  400 条全压单发送者会在第 20 条起被 429。池大小按每发送者 ≤18 条突发估算，
  不降低并发/请求数，也不改 ``budgets.json``；
* 断言 ``error_rate == 0``、``unique_msg_ids == requests``（400 个真实落库 id），
  并回读群历史确认每个返回的 msg_id 都在历史里（不再是伪造 id）。
"""

from __future__ import annotations

import argparse
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "e2e"))
from harness import Client, Suite, TransportError, make_name, password, write_evidence  # noqa: E402


def free_port(kind: str = "tcp") -> int:
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM if kind == "tcp" else socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def percentile(values: list[float], fraction: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    index = min(len(ordered) - 1, max(0, int(round(fraction * (len(ordered) - 1)))))
    return ordered[index]


def fetch_all_history(client: Client, token: str, conv: str, max_pages: int = 20) -> set[str]:
    """按 ``next_before_seq`` 游标翻完群历史，返回全部 msg_id 集合。

    用于证明压测返回的 msg_id 是真实落库的，而不是旧版静默 Drop 时回的伪造 id。
    ``before_seq=0`` 表示取最新一页；``next_before_seq`` 是本页最旧 seq，作为下一页游标。
    """
    ids: set[str] = set()
    cursor = 0
    for _ in range(max_pages):
        page = client.expect(
            "GET", f"/api/history/{conv}?limit=200&before_seq={cursor}", 200, token=token
        )
        batch = (page.body or {}).get("messages") or []
        if not batch:
            break
        for message in batch:
            msg_id = message.get("msg_id")
            if msg_id:
                ids.add(msg_id)
        next_cursor = (page.body or {}).get("next_before_seq")
        if not next_cursor:
            break
        cursor = int(next_cursor)
    return ids


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server-bin", required=True)
    parser.add_argument("--budgets", type=Path, default=Path("ci/jobs/performance/budgets.json"))
    parser.add_argument("--evidence-dir", type=Path, required=True)
    parser.add_argument("--concurrency", type=int, default=16)
    parser.add_argument("--requests", type=int, default=400)
    parser.add_argument("--health-samples", type=int, default=100)
    parser.add_argument("--history-samples", type=int, default=50)
    args = parser.parse_args()

    budgets = json.loads(args.budgets.read_text(encoding="utf-8"))
    binary = Path(args.server_bin)
    if not binary.is_file():
        raise SystemExit(f"server binary not found: {binary}")

    http_port = free_port()
    quic_port = free_port("udp")
    base = f"http://127.0.0.1:{http_port}"
    admin = "perf-" + uuid.uuid4().hex
    tmp = tempfile.TemporaryDirectory()
    log_path = Path(tmp.name, "server.log")
    pg_url = os.environ.get("WXLIKE_PG_URL") or os.environ.get("WXLIKE_TEST_PG_URL")
    if not pg_url:
        raise SystemExit(
            "WXLIKE_PG_URL/WXLIKE_TEST_PG_URL 未设置：full-stack 已 PG-only，拒绝回退 SQLite"
        )
    env = dict(os.environ)
    env.update(
        {
            "WXLIKE_STORAGE": "postgres",
            "WXLIKE_PG_URL": pg_url,
            "WXLIKE_TEST_PG_URL": pg_url,
            "WXLIKE_PG_PARTIAL_OPT_IN": "1",
            "WXLIKE_ALLOW_NONPERSISTENT_CONTENT": "1",
            "WXLIKE_MEDIA_DIR": str(Path(tmp.name, "media")),
            "WXLIKE_HTTP": f"127.0.0.1:{http_port}",
            "WXLIKE_QUIC": f"127.0.0.1:{quic_port}",
            "WXLIKE_MQ": "memory",
            "WXLIKE_DEV_INSECURE": "1",
            "WXLIKE_DEV_FAUCET": "1",
            "WXLIKE_ADMIN_TOKEN": admin,
            "WXLIKE_LIVE_INGEST_SECRET": "perf-ingest-" + uuid.uuid4().hex,
            "WXLIKE_LOG": "warn",
        }
    )
    log = log_path.open("w", encoding="utf-8")
    process = subprocess.Popen([str(binary)], env=env, stdout=log, stderr=subprocess.STDOUT)
    suite = Suite("performance", base, admin_token=admin, timeout=30.0)
    client = Client(base, 30.0, suite)
    results: dict = {
        "budgets": budgets,
        "config": {
            "concurrency": args.concurrency,
            "requests": args.requests,
            "health_samples": args.health_samples,
            "history_samples": args.history_samples,
            "budgets_file": str(args.budgets),
            "server_bin": str(binary),
        },
    }
    failed = False

    try:
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            try:
                if client.request("GET", "/health", timeout=2).status == 200:
                    break
            except TransportError:
                pass
            if process.poll() is not None:
                raise SystemExit(f"server exited during startup:\n{log_path.read_text(encoding='utf-8')[-2000:]}")
            time.sleep(0.2)
        else:
            raise SystemExit("server did not become healthy")

        alice = client.register(make_name("perf_a"), password(), "perf-device-a")
        bob = client.register(make_name("perf_b"), password(), "perf-device-b")

        # 发送者池：Send 风控按 user_id 计 20 条/10s（check 含本次尝试，串行实际
        # 放行 19）。400 条全压单发送者会在第 20 条起被 429；池大小按每发送者
        # 突发 ≤18 条估算（留 1 条余量），并发数与请求数保持 CLI 默认不变。
        pool_size = max(2, (args.requests + 17) // 18)
        pool_users = [alice, bob]
        for i in range(pool_size - 2):
            pool_users.append(
                client.register(make_name(f"perf_s{i}"), password(), f"perf-device-s{i}")
            )
        sender_tokens = [user["token"] for user in pool_users]

        # 真实群聊流量：alice 建群，bob 与其余池成员都在群里；群帧只过禁言裁决，
        # 成员扇出真实落库。旧的 d-<a>~<b> 直发在非好友时被策略 Drop（假成功根因）。
        member_ids = [user["user_id"] for user in pool_users if user["user_id"] != alice["user_id"]]
        group = client.expect(
            "POST",
            "/api/groups",
            200,
            body={"name": "perf-load-group", "member_ids": member_ids},
            token=alice["token"],
        )
        conv = (group.body or {}).get("group_id")
        if not conv:
            raise SystemExit(f"group create missing group_id: {group.text[:300]}")

        health_latencies = []
        for _ in range(args.health_samples):
            started = time.perf_counter()
            client.expect("GET", "/health", 200)
            health_latencies.append((time.perf_counter() - started) * 1000)

        send_latencies: list[float] = []
        errors: list[str] = []
        msg_ids: list[str] = []
        lock = threading.Lock()
        # 共享发号器：16 个 worker 抢 400 个请求，保证 total == args.requests，
        # 且 token 按序号在发送者池内轮转，避免单发送者触发 Send 限流。
        send_index = 0

        def worker(worker_id: int) -> None:
            nonlocal send_index
            local_client = Client(base, 30.0, suite)
            while True:
                with lock:
                    if send_index >= args.requests:
                        return
                    index = send_index
                    send_index += 1
                token = sender_tokens[index % len(sender_tokens)]
                key = f"perf-{worker_id}-{index}-{uuid.uuid4().hex[:6]}"
                started = time.perf_counter()
                try:
                    reply = local_client.send(token, conv, f"load {worker_id}/{index}", key)
                    elapsed = (time.perf_counter() - started) * 1000
                    if not reply.get("msg_id"):
                        raise RuntimeError(f"send reply: {reply}")
                    with lock:
                        send_latencies.append(elapsed)
                        msg_ids.append(reply["msg_id"])
                except (TransportError, AssertionError, RuntimeError) as exc:
                    with lock:
                        errors.append(f"worker {worker_id} index={index}: {exc}")

        started = time.perf_counter()
        threads = [threading.Thread(target=worker, args=(i,)) for i in range(args.concurrency)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        wall = time.perf_counter() - started
        total = len(send_latencies) + len(errors)

        history_latencies = []
        for _ in range(args.history_samples):
            started = time.perf_counter()
            client.expect("GET", f"/api/history/{conv}?limit=50", 200, token=alice["token"])
            history_latencies.append((time.perf_counter() - started) * 1000)

        # 落库真实性：回读群历史，每个成功回执的 msg_id 都必须在历史集合里。
        # 旧版静默 Drop 时 HTTP 回 200 + 伪造 msg_id，这一步会直接抓出「假成功」。
        history_ids = fetch_all_history(client, alice["token"], conv)
        missing_from_history = [mid for mid in msg_ids if mid not in history_ids]

        observed = {
            "health_p95_ms": round(percentile(health_latencies, 0.95), 2),
            "send_p95_ms": round(percentile(send_latencies, 0.95), 2),
            "send_p99_ms": round(percentile(send_latencies, 0.99), 2),
            "history_p95_ms": round(percentile(history_latencies, 0.95), 2),
            "error_rate": round(len(errors) / total, 6) if total else 1.0,
            "throughput_rps": round(total / wall, 2) if wall else 0.0,
            "requests": total,
            "planned_requests": args.requests,
            "unique_msg_ids": len(set(msg_ids)),
            "persisted_history_msgs": len(history_ids),
            "missing_from_history": len(missing_from_history),
            "sender_pool": len(sender_tokens),
        }
        results["observed"] = observed
        results["traffic_model"] = {
            "kind": "group",
            "group_id": conv,
            "sender_pool": len(sender_tokens),
            "per_sender_burst_cap": max(1, (args.requests + len(sender_tokens) - 1) // len(sender_tokens)),
            "note": "alice/bob 与发送者池均为群成员；群帧真实落库扇出，不再走非好友直发 Drop。",
        }
        results["errors"] = errors[:20]

        checks = [
            ("health_p95_ms", observed["health_p95_ms"] <= budgets["health_p95_ms"]),
            ("send_p95_ms", observed["send_p95_ms"] <= budgets["send_p95_ms"]),
            ("history_p95_ms", observed["history_p95_ms"] <= budgets["history_p95_ms"]),
            ("error_rate", observed["error_rate"] <= budgets["max_error_rate"]),
            ("throughput_rps", observed["throughput_rps"] >= budgets["min_throughput_rps"]),
            # 诚实流量硬断言：400 条全部成功、400 个唯一真实 msg_id、且全部回读得到。
            ("error_rate_zero", observed["error_rate"] == 0.0),
            ("all_sends_succeeded", len(msg_ids) == args.requests),
            ("unique_msg_ids", observed["unique_msg_ids"] == args.requests),
            ("all_accepted_persisted", not missing_from_history),
        ]
        failed = not all(ok for _, ok in checks)
        results["checks"] = [{"name": name, "ok": ok} for name, ok in checks]
        for name, ok in checks:
            print(f"  [{'pass' if ok else 'fail'}] {name}")
        print(json.dumps(observed, indent=2))
    finally:
        process.terminate()
        try:
            process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            process.kill()
        log.close()
        tmp.cleanup()

    write_evidence(args.evidence_dir / "performance.json", results)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
