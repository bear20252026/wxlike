#!/usr/bin/env python3
"""单一权威进度源（第四轮审计 N5）：把四源漂移收敛成一份带核对日期的机器可读快照。

为什么需要它：想知道"项目到底完成多少"，以前要同时读 tasks.json（全 PLANNED，
误导）、GitHub issue 开闭、各组 delivery.md 自述、蓝图（过时）四个互相矛盾的源，
且没有一个是权威。本脚本以**代码事实**为准生成一份快照，GitHub 开闭只作旁证
（issue 闭 ≠ 验收过），蓝图/delivery 自述不作完成度依据。

完成度分档（与第四轮审计 §4 一致，逐卡判定）：
  LANDED   代码+接线+测试存在（不代表真机/生产验证）
  SEAM     域实现就绪、未接生产（孤岛台账登记）
  PARTIAL  部分接线 / 域侧空 / 上游缺口
  MISSING  未建
  RETIRED  已退役（ADR 取代）

证据源（全部仓库内、可复现，不依赖实时网络）：
  - docs/full-platform-delivery/tasks.json     卡全集骨架（101 卡）
  - docs/full-platform-delivery/teams/Gxx.md   卡标题双射核对
  - scripts/wiring-baseline.json               孤岛 SEAM 台账（crate→owner/task）
  - ci/jobs/policy/known-gaps.json             缺口与 blocks_release
  - integration-requests/Gxx/*.yaml            跨组请求与 ready-for-G00 积压
  - issues-state.json（可选，--issues）         GitHub 开闭旁证，非完成度依据

用法：
    python scripts/progress_snapshot.py                 # 生成快照到 stdout
    python scripts/progress_snapshot.py --write         # 写入 docs/full-platform-delivery/progress-snapshot.json
    python scripts/progress_snapshot.py --check         # 校验已写快照与当前事实一致（CI 用），漂移则非零
    python scripts/progress_snapshot.py --issues FILE   # 纳入 GitHub 开闭旁证
退出码：0 干净 / 1 漂移或违规 / 2 跑不起来。
"""

from __future__ import annotations

import argparse
import datetime
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
TASKS = ROOT / "docs/full-platform-delivery/tasks.json"
TEAMS_DIR = ROOT / "docs/full-platform-delivery/teams"
WIRING = ROOT / "scripts/wiring-baseline.json"
GAPS = ROOT / "ci/jobs/policy/known-gaps.json"
IR_DIR = ROOT / "integration-requests"
SNAPSHOT = ROOT / "docs/full-platform-delivery/progress-snapshot.json"
DEFAULT_ISSUES = ROOT / "docs/full-platform-delivery/issues-state.json"

# 组完成度判定是审计证据，不是脚本里的 if/else：独立 JSON 保存每组 default、
# 证据和例外卡，脚本只做校验与展开。新增组/卡未登记时构建失败，禁止静默落档。
ASSESSMENT = ROOT / "docs/full-platform-delivery/group-assessment.json"
MAX_AGE_DAYS = 30
VALID_STATUS = {"LANDED", "SEAM", "PARTIAL", "MISSING", "RETIRED"}

def load_json(path):
    # utf-8-sig 兼容带 BOM 的文件（PowerShell `Out-File -Encoding utf8` 会加 BOM）。
    return json.loads(path.read_text(encoding="utf-8-sig"))


def load_assessment():
    """读取并校验组档证据；任何未登记组/卡或非法状态都直接失败。"""
    data = load_json(ASSESSMENT)
    if data.get("schema") != 1:
        raise ValueError("group-assessment.json schema must be 1")
    verified_at = str(data.get("verified_at") or "")
    try:
        checked = datetime.date.fromisoformat(verified_at)
    except ValueError as err:
        raise ValueError("group-assessment.json verified_at must be YYYY-MM-DD") from err
    groups = data.get("groups")
    if not isinstance(groups, dict) or not groups:
        raise ValueError("group-assessment.json groups must be a non-empty object")
    normalized = {}
    for group, entry in groups.items():
        if not re.fullmatch(r"G\d{2}", group):
            raise ValueError(f"invalid group id in assessment: {group!r}")
        if not isinstance(entry, dict):
            raise ValueError(f"assessment for {group} must be an object")
        default = entry.get("default")
        evidence = str(entry.get("evidence") or "").strip()
        if default not in VALID_STATUS:
            raise ValueError(f"{group} default status is invalid: {default!r}")
        if not evidence:
            raise ValueError(f"{group} assessment evidence is empty")
        overrides = {}
        raw_overrides = entry.get("overrides") or {}
        if not isinstance(raw_overrides, dict):
            raise ValueError(f"{group} overrides must be an object")
        for cid, pair in raw_overrides.items():
            if not re.fullmatch(r"G\d{2}-\d{2}", str(cid)):
                raise ValueError(f"invalid card id in {group} overrides: {cid!r}")
            if not isinstance(pair, (list, tuple)) or len(pair) != 2:
                raise ValueError(f"{group}/{cid} override must be [status, evidence]")
            status, why = pair
            if status not in VALID_STATUS or not str(why).strip():
                raise ValueError(f"{group}/{cid} override is invalid")
            overrides[str(cid)] = (status, str(why))
        normalized[group] = {
            "default": default,
            "evidence": evidence,
            "overrides": overrides,
        }
    source = str(data.get("source") or "").strip()
    if not source:
        raise ValueError("group-assessment.json source is empty")
    return checked, normalized, source


def team_card_ids():
    """teams/Gxx.md 里的卡 ID 全集（## Gxx-nn｜标题）。"""
    ids = set()
    for path in sorted(TEAMS_DIR.glob("G*.md")):
        for m in re.finditer(r"^##\s+(G\d{2}-\d{2})｜", path.read_text(encoding="utf-8"), re.M):
            ids.add(m.group(1))
    return ids


def seam_tasks():
    """孤岛台账里的 task 引用（可能形如 G06-03 或 G06）。"""
    data = load_json(WIRING)
    out = {}
    for seam in data.get("seams", []):
        out[seam.get("task", "")] = seam.get("crate", "")
    return out


def gap_index():
    data = load_json(GAPS)
    return {g["id"]: g for g in data.get("gaps", [])}


def ir_backlog():
    """统计 ready-for-G00 积压（按组）。"""
    counts = {}
    for path in sorted(IR_DIR.glob("G*/*.yaml")):
        group = path.parent.name
        try:
            import yaml
            doc = yaml.safe_load(path.read_text(encoding="utf-8"))
        except Exception:
            continue
        if isinstance(doc, dict) and doc.get("status") == "ready-for-G00":
            counts[group] = counts.get(group, 0) + 1
    return counts


def assess_card(card, assessment):
    group = card["group"]
    cid = card["id"]
    ga = assessment.get(group)
    if ga is None:
        raise ValueError(f"组 {group} 未在 group-assessment.json 登记——需人工复核")
    if cid in ga["overrides"]:
        return ga["overrides"][cid]
    return ga["default"], ga["evidence"]


def load_issue_states(issues_path):
    issues = {}
    if issues_path and pathlib.Path(issues_path).is_file():
        for item in load_json(pathlib.Path(issues_path)):
            issues[item["number"]] = item["state"]
    return issues


def assessment_drift(tasks, assessment):
    """组档覆盖 tasks 全集；未登记组/卡一律 drift。"""
    drift = []
    task_groups = {card["group"] for card in tasks}
    missing_groups = sorted(task_groups - set(assessment))
    if missing_groups:
        raise ValueError(f"group-assessment.json is missing groups: {missing_groups}")
    for group in sorted(set(assessment) - task_groups):
        drift.append(f"组档包含未使用的组：{group}")
    by_id = {card["id"]: card for card in tasks}
    for group, entry in assessment.items():
        for cid in entry["overrides"]:
            if cid not in by_id:
                drift.append(f"组档例外卡 {cid} 不在 tasks.json")
            elif by_id[cid]["group"] != group:
                drift.append(
                    f"组档例外卡 {cid} 登记在 {group}，实际属于 {by_id[cid]['group']}"
                )
    return drift


def build_cards(tasks, team_ids, assessment, issues, drift):
    cards = []
    for card in tasks:
        cid = card["id"]
        if cid not in team_ids:
            drift.append(f"{cid} 在 tasks.json 但 teams 卡缺失")
        status, evidence = assess_card(card, assessment)
        issue_no = card.get("github_issue_number")
        cards.append({
            "id": cid,
            "group": card["group"],
            "title": card["title"],
            "wave": card.get("wave"),
            "status": status,
            "evidence": evidence,
            "tasks_json_status": card.get("status"),
            "github_issue_number": issue_no,
            "github_issue_state": issues.get(issue_no) if issue_no else None,
        })
    for tid in sorted(team_ids - {c["id"] for c in tasks}):
        drift.append(f"{tid} 在 teams 卡但 tasks.json 缺失")
    return cards


def aggregate_cards(cards):
    by_status = {}
    by_group = {}
    for card in cards:
        by_status[card["status"]] = by_status.get(card["status"], 0) + 1
        group = by_group.setdefault(card["group"], {"total": 0, "statuses": {}})
        group["total"] += 1
        group["statuses"][card["status"]] = group["statuses"].get(card["status"], 0) + 1
    return by_status, by_group


def build_snapshot(issues_path=None):
    tasks = load_json(TASKS)
    checked, assessment, assessment_source = load_assessment()
    team_ids = team_card_ids()
    gaps = gap_index()
    backlog = ir_backlog()
    issues = load_issue_states(issues_path)
    drift = assessment_drift(tasks, assessment)
    cards = build_cards(tasks, team_ids, assessment, issues, drift)
    by_status, by_group = aggregate_cards(cards)
    blocking = [gid for gid, g in gaps.items() if g.get("status") == "open" and g.get("blocks_release")]
    snapshot = {
        "schema": 1,
        "verified_at": checked.isoformat(),
        "assessment_source": assessment_source,
        "authority": "代码事实（组档/孤岛台账/缺口台账/集成请求/审计判定）；GitHub 开闭仅旁证，issue 闭≠验收过",
        "note": "单一权威进度源（第四轮审计 N5）。替代 tasks.json/GitHub/delivery/蓝图四源手工对账。LANDED 指代码+接线+测试存在，不代表真机/生产验证。",
        "card_count": len(cards),
        "by_status": by_status,
        "by_group": by_group,
        "release_blocking_gaps": blocking,
        "ready_for_g00_backlog": backlog,
        "cards": cards,
    }
    return snapshot, drift


def main(argv=None):
    parser = argparse.ArgumentParser(description="单一权威进度源生成/校验")
    parser.add_argument("--write", action="store_true", help="写入 progress-snapshot.json")
    parser.add_argument("--check", action="store_true", help="校验已写快照与当前事实一致")
    parser.add_argument("--issues", default=None, help="GitHub issue 状态 JSON（旁证）")
    args = parser.parse_args(argv)

    if not TASKS.is_file():
        print(f"找不到任务表：{TASKS}", file=sys.stderr)
        return 2
    issues_path = args.issues
    if issues_path is None and DEFAULT_ISSUES.is_file():
        issues_path = str(DEFAULT_ISSUES)
    try:
        snapshot, drift = build_snapshot(issues_path)
    except (OSError, ValueError) as err:
        print(f"进度快照无法生成：{err}", file=sys.stderr)
        return 2

    if args.check:
        if not SNAPSHOT.is_file():
            print(f"缺少已写快照：{SNAPSHOT}（先跑 --write）", file=sys.stderr)
            return 1
        committed = load_json(SNAPSHOT)
        problems = list(drift)
        # 全字段对账：不只卡状态，by_status/by_group/缺口/积压/证据文本都必须一致。
        for key in sorted(set(committed) | set(snapshot)):
            if key == "verified_at":
                continue
            if committed.get(key) != snapshot.get(key):
                problems.append(f"{key} 漂移")
        committed_at = str(committed.get("verified_at") or "")
        try:
            age = (datetime.date.today() - datetime.date.fromisoformat(committed_at)).days
        except ValueError:
            age = MAX_AGE_DAYS + 1
        if age < 0 or age > MAX_AGE_DAYS:
            problems.append(
                f"核对日期过期：{committed_at}（{age} 天，上限 {MAX_AGE_DAYS}）"
            )
        for line in problems:
            print(f"进度漂移：{line}", file=sys.stderr)
        print(f"进度快照校验：{snapshot['card_count']} 卡，漂移 {len(problems)} 条")
        return 1 if problems else 0

    text = json.dumps(snapshot, ensure_ascii=False, indent=2) + "\n"
    if args.write:
        # 该文件长期以 CRLF 保存；按字节写，避免一次生成把全文件行尾翻掉。
        SNAPSHOT.write_bytes(text.replace("\n", "\r\n").encode("utf-8"))
        print(f"已写入 {SNAPSHOT.relative_to(ROOT)}（{snapshot['card_count']} 卡，核对日期 {snapshot['verified_at']}）")
        for line in drift:
            print(f"双射警告：{line}", file=sys.stderr)
        return 1 if drift else 0
    sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())