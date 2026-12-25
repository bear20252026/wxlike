#!/usr/bin/env python3
"""Minimal stdlib-only WebSocket client for the wxlike `/ws` gateway.

The gateway speaks the SAME binary wire protocol as QUIC: one RFC6455 binary
frame per bincode `WireFrame`, `Hello { token }` first, `HelloAck` back.
The gateway only accepts protocol v3: `ClientHello{device_id, protocol=3,
caps=Resume}` followed by `Hello{token}`, answered by `HelloAck` + `Auth`.
This helper exists so the 0.6.0 smoke can assert **real-time push over a real
socket** without adding a third-party Python dependency (the existing e2e
harness is stdlib-only so it runs in minimal CI containers).

It implements just enough of RFC6455 for a client: masked client frames,
unmasked server frames, ping/pong and close. It is NOT a general WS library.
"""

from __future__ import annotations

import base64
import hashlib
import os
import socket
import struct
import time
from typing import Optional

# bincode default encoding: enum discriminant is a u32 little-endian.
VARIANT_HELLO = 0
VARIANT_HELLO_ACK = 1
VARIANT_HELLO_REJECT = 2
VARIANT_MSG = 3
VARIANT_CLIENT_HELLO = 5
VARIANT_AUTH = 6

OPCODE_CONT = 0x0
OPCODE_TEXT = 0x1
OPCODE_BINARY = 0x2
OPCODE_CLOSE = 0x8
OPCODE_PING = 0x9
OPCODE_PONG = 0xA


def bincode_string(value: str) -> bytes:
    raw = value.encode("utf-8")
    return struct.pack("<Q", len(raw)) + raw


def client_hello_frame(device_id: str = "smoke-ws-device") -> bytes:
    """WireFrame::ClientHello { device_id, protocol=3, caps=Resume(2) }."""
    return (
        struct.pack("<I", VARIANT_CLIENT_HELLO)
        + bincode_string(device_id)
        + struct.pack("<B", 3)
        + struct.pack("<I", 2)
    )


def hello_frame(token: str) -> bytes:
    """WireFrame::Hello { token } — variant 0, then one String."""
    return struct.pack("<I", VARIANT_HELLO) + bincode_string(token)


def decode_bincode_string(buf: bytes, offset: int) -> tuple[str, int]:
    (length,) = struct.unpack_from("<Q", buf, offset)
    offset += 8
    value = buf[offset : offset + length].decode("utf-8")
    return value, offset + length


def decode_hello_ack(payload: bytes) -> tuple[str, str]:
    """Return (user_id, session_id) from a HelloAck frame."""
    (variant,) = struct.unpack_from("<I", payload, 0)
    if variant != VARIANT_HELLO_ACK:
        raise ValueError(f"expected HelloAck variant {VARIANT_HELLO_ACK}, got {variant}")
    user_id, off = decode_bincode_string(payload, 4)
    session_id, _ = decode_bincode_string(payload, off)
    return user_id, session_id


class MiniWS:
    """One masked client connection to `ws://host:port/path`."""

    def __init__(self, host: str, port: int, path: str = "/ws", timeout: float = 10.0):
        self.host = host
        self.port = port
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.settimeout(timeout)
        self._buffer = b""
        self._handshake(path)

    def _handshake(self, path: str) -> None:
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        request = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {self.host}:{self.port}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n\r\n"
        )
        self.sock.sendall(request.encode("ascii"))
        head = self._read_until(b"\r\n\r\n")
        first = head.split(b"\r\n", 1)[0]
        if b" 101 " not in first:
            raise ConnectionError(f"WS handshake failed: {first!r}")
        accept = base64.b64encode(
            hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()
        ).decode("ascii")
        if accept.encode() not in head:
            raise ConnectionError("WS handshake accept mismatch")

    def _read_until(self, marker: bytes) -> bytes:
        while marker not in self._buffer:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise ConnectionError("WS closed during handshake")
            self._buffer += chunk
        head, _, rest = self._buffer.partition(marker)
        self._buffer = rest
        return head + marker

    def _recv_exact(self, size: int) -> bytes:
        while len(self._buffer) < size:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise ConnectionError("WS closed mid-frame")
            self._buffer += chunk
        out = self._buffer[:size]
        self._buffer = self._buffer[size:]
        return out

    def send_binary(self, payload: bytes) -> None:
        mask = os.urandom(4)
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        header = bytearray([0x80 | OPCODE_BINARY])
        length = len(payload)
        if length < 126:
            header.append(0x80 | length)
        elif length < 65536:
            header.append(0x80 | 126)
            header += struct.pack(">H", length)
        else:
            header.append(0x80 | 127)
            header += struct.pack(">Q", length)
        header += mask
        self.sock.sendall(bytes(header) + masked)

    def recv_frame(self, timeout: Optional[float] = None) -> tuple[int, bytes]:
        if timeout is not None:
            self.sock.settimeout(timeout)
        b0, b1 = self._recv_exact(2)
        opcode = b0 & 0x0F
        masked = bool(b1 & 0x80)
        length = b1 & 0x7F
        if length == 126:
            length = struct.unpack(">H", self._recv_exact(2))[0]
        elif length == 127:
            length = struct.unpack(">Q", self._recv_exact(8))[0]
        mask = self._recv_exact(4) if masked else b""
        payload = self._recv_exact(length) if length else b""
        if masked:
            payload = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        if opcode == OPCODE_PING:
            self._send_control(OPCODE_PONG, payload)
            return self.recv_frame(timeout)
        if opcode == OPCODE_CLOSE:
            raise ConnectionError("WS close frame received")
        return opcode, payload

    def _send_control(self, opcode: int, payload: bytes) -> None:
        mask = os.urandom(4)
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        self.sock.sendall(bytes([0x80 | opcode, 0x80 | len(payload)]) + mask + masked)

    def send_hello(self, token: str, device_id: str = "smoke-ws-device") -> None:
        self.send_binary(client_hello_frame(device_id))
        self.send_binary(hello_frame(token))

    def wait_hello_ack(self, timeout: float = 10.0) -> str:
        deadline = time.monotonic() + timeout
        acked: Optional[str] = None
        while time.monotonic() < deadline:
            _, payload = self.recv_frame(timeout=max(0.1, deadline - time.monotonic()))
            variant = struct.unpack_from("<I", payload, 0)[0]
            if variant == VARIANT_HELLO_ACK:
                user_id, _ = decode_hello_ack(payload)
                acked = user_id
                continue  # v3: Auth 紧随 HelloAck
            if variant == VARIANT_AUTH and acked is not None:
                return acked
            if variant == VARIANT_HELLO_REJECT:
                reason, _ = decode_bincode_string(payload, 4)
                raise ConnectionError(f"handshake rejected: {reason}")
            raise ConnectionError(f"expected HelloAck+Auth, got variant {variant}")
        raise TimeoutError("no v3 HelloAck+Auth within timeout")

    def wait_for_msg_id(self, msg_id_hex: str, timeout: float = 12.0) -> bytes:
        """Wait for a binary WireFrame whose Envelope carries this 16-byte id."""
        needle = bytes.fromhex(msg_id_hex)
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            opcode, payload = self.recv_frame(timeout=max(0.1, deadline - time.monotonic()))
            if opcode != OPCODE_BINARY:
                continue
            if needle in payload:
                return payload
        raise TimeoutError(f"msg_id {msg_id_hex} not pushed over WS within {timeout}s")

    def close(self) -> None:
        try:
            self._send_control(OPCODE_CLOSE, b"")
        except OSError:
            pass
        try:
            self.sock.close()
        except OSError:
            pass
