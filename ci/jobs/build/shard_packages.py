#!/usr/bin/env python3
"""Quick 档 changed-package 列表的轮转分片（纯函数 + CLI）。

背景：``test`` job 在 quick 档（``full_tier=false``）对 select 输出的
``packages``（JSON 数组，元素为 ``Cargo.toml`` manifest 路径）串行
``cargo test --manifest-path`` 循环，是 quick ubuntu 关键路径瓶颈。
本模块把列表按索引轮转（round-robin）分到 ``shard_count`` 个 shard，
GitHub Actions matrix 为每个 shard 起一条腿并行执行。

设计约束：
* 不新增 select output（``select_targets.py`` 不归本批）；分片只消费既有
  ``needs.select.outputs.packages``，由 workflow 表达式注入 ``PACKAGES``。
* 纯函数 :func:`shard_packages` 不依赖网络 / Docker / cargo，单测可直接调用，
  证明「任意 PACKAGES 列表下，各 shard 并集 == 全部、交集为空、无漏无重」。
* 空分片返回空列表；workflow 侧显式打印并成功（不把空分片误判为失败）。

CLI：
    PACKAGES='["crates/a/Cargo.toml","server/Cargo.toml"]' \
      python3 ci/jobs/build/shard_packages.py --shard 0 --count 2
    # 每行打印一个分到本 shard 的 manifest 路径；无输出即空分片。
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from typing import Iterable, List


def shard_packages(
    packages: Iterable[str], shard_index: int, shard_count: int
) -> List[str]:
    """Return the packages assigned to ``shard_index`` via round-robin.

    分配规则：``index % shard_count == shard_index``。对任意输入列表，所有
    shard 的返回值两两不交且并集等于原列表（保持原顺序）。

    Raises:
        ValueError: ``shard_count <= 0`` 或 ``shard_index`` 越界。
    """
    if not isinstance(shard_count, int) or shard_count <= 0:
        raise ValueError(f"shard_count must be a positive int, got {shard_count!r}")
    if not isinstance(shard_index, int) or not (0 <= shard_index < shard_count):
        raise ValueError(
            f"shard_index must be in [0, {shard_count - 1}], got {shard_index!r}"
        )
    return [
        pkg
        for index, pkg in enumerate(packages)
        if index % shard_count == shard_index
    ]


def _parse_packages(raw: str) -> List[str]:
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise ValueError(f"PACKAGES is not valid JSON: {exc}") from exc
    if not isinstance(data, list) or not all(isinstance(item, str) for item in data):
        raise ValueError("PACKAGES must be a JSON array of strings")
    return data


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--packages-json",
        default=os.environ.get("PACKAGES", "[]"),
        help="JSON array of manifest paths (defaults to $PACKAGES)",
    )
    parser.add_argument("--shard", type=int, required=True, help="0-based shard index")
    parser.add_argument("--count", type=int, required=True, help="total shard count")
    args = parser.parse_args(argv)

    packages = _parse_packages(args.packages_json)
    for manifest in shard_packages(packages, args.shard, args.count):
        print(manifest)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
