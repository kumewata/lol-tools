"""Keystone comparison CLI for latest lol_review findings."""

from __future__ import annotations

import json
import statistics
from collections import defaultdict
from pathlib import Path
from typing import Any

import typer
from rich.console import Console
from rich.table import Table

from lol_tools.matchup import load_findings

console = Console()
app = typer.Typer(help="ルーン（キーストーン）別の比較")

_REPO_ROOT = Path(__file__).resolve().parent.parent.parent
_LATEST_FINDINGS_PATH = _REPO_ROOT / "packages" / "lol_review" / "output" / "latest_findings.json"

QUEUE_GROUPS: list[tuple[str, set[str] | None]] = [
    ("ドラフト", {"400"}),
    ("ランク", {"420", "440"}),
    ("その他", None),
]
UNKNOWN_KEYSTONE = "不明（ルーン未取得）"
DEATH_BUCKETS = [("0-10", 0, 600), ("10-15", 600, 900), ("15-25", 900, 1500), ("25-", 1500, None)]
FLAT_FROM, FLAT_TO = 3, 10  # minute m -> m+1 for m in [3, 10)
FRAME_TOLERANCE = 5  # seconds; timeline frames land a little after each minute


@app.callback()
def runes() -> None:
    """ルーン（キーストーン）別の比較。"""


def _value_at(timeline: list[dict[str, Any]], key: str, minute: int) -> int | None:
    for entry in timeline:
        ts = entry.get("timestamp")
        if isinstance(ts, int | float) and abs(ts - minute * 60) <= FRAME_TOLERANCE:
            value = entry.get(key)
            return value if isinstance(value, int) else None
    return None


def keystone_label(match: dict[str, Any]) -> str:
    runes = match.get("runes")
    keystone = runes.get("keystone") if isinstance(runes, dict) else None
    if not isinstance(keystone, dict):
        return UNKNOWN_KEYSTONE
    name, name_ja = keystone.get("name"), keystone.get("name_ja")
    if name and name_ja:
        return f"{name}（{name_ja}）"
    return name or name_ja or f"id:{keystone.get('id')}"


def queue_group(match: dict[str, Any]) -> str:
    queue = str(match.get("queue_type", ""))
    for label, queues in QUEUE_GROUPS:
        if queues is None or queue in queues:
            return label
    return QUEUE_GROUPS[-1][0]


def game_metrics(match: dict[str, Any], stats: dict[str, Any] | None) -> dict[str, Any]:
    """Per-game numbers. Timeline-based values are None when player_stats is missing."""
    row: dict[str, Any] = {
        "match_id": match.get("match_id"),
        "win": bool(match.get("win")),
        "kills": match.get("kills", 0),
        "deaths": match.get("deaths", 0),
        "assists": match.get("assists", 0),
        "duration": match.get("game_duration_seconds", 0),
    }
    if stats is None:
        return row
    jungle = stats.get("jungle_cs_timeline") or []
    j = {m: _value_at(jungle, "jungle_cs", m) for m in range(FLAT_FROM, 21)}
    row["lv4"] = next((e["timestamp"] for e in stats.get("level_ups") or [] if e.get("level") == 4), None)
    row["jcs10"], row["jcs15"], row["jcs20"] = j[10], j[15], j[20]
    row["jgain10_20"] = j[20] - j[10] if j[20] is not None and j[10] is not None else None
    deaths = stats.get("death_timestamps") or []
    row["deaths_by_phase"] = [
        sum(1 for t in deaths if t >= lo and (hi is None or t < hi)) for _, lo, hi in DEATH_BUCKETS
    ]
    pairs = [(j[m], j[m + 1]) for m in range(FLAT_FROM, FLAT_TO) if j[m] is not None and j[m + 1] is not None]
    row["flat_minutes"] = sum(1 for a, b in pairs if b - a <= 0)
    row["flat_checked"] = len(pairs)
    takedowns = (stats.get("kill_timestamps") or []) + (stats.get("assist_timestamps") or [])
    row["takedowns_pre15"] = sum(1 for t in takedowns if t < 900)
    return row


def _mean(values: list[float | int | None]) -> float | None:
    xs = [v for v in values if v is not None]
    return round(float(statistics.mean(xs)), 2) if xs else None


def _median(values: list[float | int | None]) -> float | None:
    xs = [v for v in values if v is not None]
    return statistics.median(xs) if xs else None


def summarize(rows: list[dict[str, Any]]) -> dict[str, Any]:
    games = len(rows)
    wins = sum(1 for r in rows if r["win"])
    timed = [r for r in rows if "deaths_by_phase" in r]
    flat_checked = sum(r["flat_checked"] for r in timed)
    return {
        "games": games,
        "wins": wins,
        "losses": games - wins,
        "win_rate": round(wins / games, 4) if games else 0.0,
        "avg_kills": _mean([r["kills"] for r in rows]),
        "avg_deaths": _mean([r["deaths"] for r in rows]),
        "avg_assists": _mean([r["assists"] for r in rows]),
        "timeline_games": len(timed),
        "lv4_median_seconds": _median([r.get("lv4") for r in timed]),
        "avg_jungle_cs_10": _mean([r.get("jcs10") for r in timed]),
        "avg_jungle_cs_15": _mean([r.get("jcs15") for r in timed]),
        "avg_jungle_cs_20": _mean([r.get("jcs20") for r in timed]),
        "avg_jungle_cs_gain_10_20": _mean([r.get("jgain10_20") for r in timed]),
        "games_reaching_20": sum(1 for r in timed if r.get("jgain10_20") is not None),
        "deaths_per_game_by_phase": {
            label: round(sum(r["deaths_by_phase"][i] for r in timed) / len(timed), 2) if timed else None
            for i, (label, _, _) in enumerate(DEATH_BUCKETS)
        },
        "flat_jungle_minutes_3_10": sum(r["flat_minutes"] for r in timed),
        "flat_jungle_minutes_checked": flat_checked,
        "avg_takedowns_before_15": _mean([r.get("takedowns_pre15") for r in timed]),
    }


def build_rune_comparison(
    data: dict[str, Any], champion: str | None = None, role: str | None = None
) -> dict[str, Any]:
    """Group matches by queue (ドラフト / ランク / その他) and keystone, then summarize each group."""
    stats_by_id = {
        ps.get("match_id"): ps for ps in data.get("player_stats", []) if isinstance(ps, dict)
    }
    grouped: dict[str, dict[str, list[dict[str, Any]]]] = defaultdict(lambda: defaultdict(list))
    for match in data.get("matches", []):
        if not isinstance(match, dict):
            continue
        if champion and str(match.get("champion", "")).lower() != champion.lower():
            continue
        if role and str(match.get("role", "")).upper() != role.upper():
            continue
        row = game_metrics(match, stats_by_id.get(match.get("match_id")))
        grouped[queue_group(match)][keystone_label(match)].append(row)

    queues = []
    for label, _ in QUEUE_GROUPS:
        if label not in grouped:
            continue
        keystones = [
            {"keystone": keystone, **summarize(rows)}
            for keystone, rows in sorted(grouped[label].items(), key=lambda kv: (-len(kv[1]), kv[0]))
        ]
        queues.append({"queue": label, "keystones": keystones})
    return {
        "summoner": data.get("summoner"),
        "generated_at": data.get("generated_at"),
        "filters": {"champion": champion, "role": role},
        "queues": queues,
    }


def _fmt(value: object, *, digits: int = 1) -> str:
    if value is None:
        return "-"
    if isinstance(value, float):
        return f"{value:.{digits}f}"
    return str(value)


def _fmt_time(seconds: float | None) -> str:
    if seconds is None:
        return "-"
    s = int(seconds)
    return f"{s // 60}:{s % 60:02d}"


_ROWS: list[tuple[str, Any]] = [
    ("試合数", lambda k: str(k["games"])),
    ("勝敗", lambda k: f"{k['wins']}-{k['losses']}（{k['win_rate'] * 100:.0f}%）"),
    ("K / D / A（平均）", lambda k: f"{_fmt(k['avg_kills'])} / {_fmt(k['avg_deaths'])} / {_fmt(k['avg_assists'])}"),
    ("Lv4 到達（中央値）", lambda k: _fmt_time(k["lv4_median_seconds"])),
    ("ジャングル CS @10 / @15 / @20", lambda k: " / ".join(
        _fmt(k[f"avg_jungle_cs_{m}"]) for m in (10, 15, 20))),
    ("10〜20 分のジャングル CS の増加", lambda k: f"{_fmt(k['avg_jungle_cs_gain_10_20'])}（{k['games_reaching_20']} 試合）"),
    ("デス/試合 0-10 / 10-15 / 15-25 / 25-", lambda k: " / ".join(
        _fmt(v, digits=2) for v in k["deaths_per_game_by_phase"].values())),
    ("3〜10 分にジャングル CS が増えなかった分", lambda k: (
        f"{k['flat_jungle_minutes_3_10']} / {k['flat_jungle_minutes_checked']} 分")),
    ("15 分までのキル関与（K+A、平均）", lambda k: _fmt(k["avg_takedowns_before_15"], digits=2)),
]


def _print_queue(queue: dict[str, Any]) -> None:
    table = Table(title=queue["queue"], show_header=True)
    table.add_column("指標")
    for k in queue["keystones"]:
        table.add_column(k["keystone"], justify="right")
    for name, render in _ROWS:
        table.add_row(name, *(render(k) for k in queue["keystones"]))
    console.print(table)


@app.command("compare")
def compare(
    findings_json: Path = typer.Option(
        _LATEST_FINDINGS_PATH,
        "--findings-json",
        exists=True,
        dir_okay=False,
        help="入力となる latest_findings.json",
    ),
    champion: str | None = typer.Option(None, "--champion", help="チャンピオンで絞る（例: Talon）"),
    role: str | None = typer.Option(None, "--role", help="ロールで絞る（例: JUNGLE）"),
    json_output: bool = typer.Option(False, "--json", help="JSON で出力"),
) -> None:
    """latest_findings.json の試合をキュー別・キーストーン別に並べて比べる。"""
    payload = build_rune_comparison(load_findings(findings_json), champion=champion, role=role)

    if json_output:
        print(json.dumps(payload, ensure_ascii=False))
        return

    console.print(f"[bold]Rune Comparison[/] {payload.get('summoner') or '-'}")
    if not payload["queues"]:
        console.print("該当する試合がありません。")
        return
    for queue in payload["queues"]:
        _print_queue(queue)
    unknown = sum(
        k["games"] for q in payload["queues"] for k in q["keystones"] if k["keystone"] == UNKNOWN_KEYSTONE
    )
    if unknown:
        console.print(
            f"ルーンが記録されていない試合が {unknown} 件あります。"
            "`uv run lol-tools review --count <件数>` で取り直すと入ります。"
        )


__all__ = ["app", "build_rune_comparison", "game_metrics", "keystone_label", "queue_group"]
