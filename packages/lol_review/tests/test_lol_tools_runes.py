from __future__ import annotations

import json

from typer.testing import CliRunner

from lol_tools.runes import UNKNOWN_KEYSTONE, app, build_rune_comparison, game_metrics

ELECTROCUTE = {"id": 8112, "name": "Electrocute", "name_ja": "電撃"}
FLEET = {"id": 8021, "name": "Fleet Footwork", "name_ja": "フリートフットワーク"}


def _match(mid: str, queue: str, keystone: dict | None, win: bool, champion: str = "Talon") -> dict:
    return {
        "match_id": mid, "champion": champion, "role": "JUNGLE", "queue_type": queue,
        "win": win, "kills": 6, "deaths": 3, "assists": 4, "game_duration_seconds": 1800,
        "runes": {"keystone": keystone} if keystone else None,
    }


def _stats(mid: str, jcs: list[int], lv4: int = 175) -> dict:
    """jcs[m] = jungle CS at minute m; frames land 1 second after each minute."""
    return {
        "match_id": mid,
        "jungle_cs_timeline": [{"timestamp": m * 60 + 1, "jungle_cs": v} for m, v in enumerate(jcs)],
        "level_ups": [{"timestamp": 100, "level": 3}, {"timestamp": lv4, "level": 4}],
        "death_timestamps": [500, 700, 1000, 1600],
        "kill_timestamps": [400, 950],
        "assist_timestamps": [800],
    }


# 3->4 and 6->7 are flat; 21 frames (0..20)
JCS = [0, 4, 12, 20, 20, 28, 36, 36, 44, 52, 60, 66, 72, 78, 84, 90, 96, 102, 108, 114, 120]


def _data() -> dict:
    matches = [
        _match("d1", "400", ELECTROCUTE, True),
        _match("d2", "400", FLEET, False),
        _match("d3", "400", FLEET, True),
        _match("r1", "420", ELECTROCUTE, False),
        _match("r2", "440", None, True),
        _match("x1", "400", FLEET, True, champion="Zed"),
    ]
    return {
        "summoner": "Player#JP1",
        "matches": matches,
        "player_stats": [_stats(m["match_id"], JCS) for m in matches if m["match_id"] != "d3"],
    }


def test_game_metrics_definitions() -> None:
    row = game_metrics(_match("d1", "400", ELECTROCUTE, True), _stats("d1", JCS))
    assert row["lv4"] == 175
    assert (row["jcs10"], row["jcs15"], row["jcs20"]) == (60, 90, 120)
    assert row["jgain10_20"] == 60
    assert row["deaths_by_phase"] == [1, 1, 1, 1]
    assert (row["flat_minutes"], row["flat_checked"]) == (2, 7)
    assert row["takedowns_pre15"] == 2  # 400 kill + 800 assist; 950 is after 15:00


def test_short_game_has_no_20_minute_values() -> None:
    row = game_metrics(_match("d1", "400", ELECTROCUTE, True), _stats("d1", JCS[:16]))
    assert row["jcs20"] is None
    assert row["jgain10_20"] is None


def test_groups_by_queue_and_keystone() -> None:
    payload = build_rune_comparison(_data(), champion="talon", role="jungle")
    queues = {q["queue"]: {k["keystone"]: k for k in q["keystones"]} for q in payload["queues"]}
    assert list(queues) == ["ドラフト", "ランク"]
    draft = queues["ドラフト"]
    fleet = draft["Fleet Footwork（フリートフットワーク）"]
    assert (fleet["games"], fleet["wins"], fleet["losses"]) == (2, 1, 1)
    # d3 has no player_stats: counted in W-L but not in timeline metrics
    assert fleet["timeline_games"] == 1
    assert fleet["avg_jungle_cs_gain_10_20"] == 60
    assert fleet["deaths_per_game_by_phase"] == {"0-10": 1.0, "10-15": 1.0, "15-25": 1.0, "25-": 1.0}
    assert draft["Electrocute（電撃）"]["lv4_median_seconds"] == 175
    assert set(queues["ランク"]) == {"Electrocute（電撃）", UNKNOWN_KEYSTONE}


def test_champion_filter_excludes_other_champions() -> None:
    payload = build_rune_comparison(_data(), champion="Zed")
    assert [k["games"] for q in payload["queues"] for k in q["keystones"]] == [1]


def test_compare_cli_json(tmp_path) -> None:
    path = tmp_path / "latest_findings.json"
    path.write_text(json.dumps(_data()), encoding="utf-8")
    result = CliRunner().invoke(app, ["compare", "--findings-json", str(path), "--champion", "Talon", "--json"])
    assert result.exit_code == 0, result.output
    assert json.loads(result.stdout)["queues"][0]["queue"] == "ドラフト"


def test_compare_cli_table_mentions_refetch(tmp_path) -> None:
    path = tmp_path / "latest_findings.json"
    path.write_text(json.dumps(_data()), encoding="utf-8")
    result = CliRunner().invoke(app, ["compare", "--findings-json", str(path)])
    assert result.exit_code == 0, result.output
    assert "ドラフト" in result.stdout
    assert "lol-tools review --count" in result.stdout
