"""Tests for the timeline fields added for jungle analysis.

cs_timeline, opponent_timelines, champion_kill_events, elite_monster_kills.
Event shapes follow a real ELITE_MONSTER_KILL from findings.json
(killerId, killerTeamId, monsterType, monsterSubType, position, assistingParticipantIds).
"""

from __future__ import annotations

import json

from lol_review.models import PlayerStats
from lol_review.riot_client import (
    RiotClient,
    resolve_team_id,
    resolve_tracked_opponents,
)

POSITIONS = ["TOP", "JUNGLE", "MIDDLE", "BOTTOM", "UTILITY"]


def _match(my_pid: int) -> dict:
    participants = []
    for team_id, offset in ((100, 0), (200, 5)):
        for i, position in enumerate(POSITIONS):
            pid = offset + i + 1
            participants.append({
                "participantId": pid,
                "puuid": "me" if pid == my_pid else f"p{pid}",
                "teamId": team_id,
                "teamPosition": position,
                "championName": f"Champ{pid}",
            })
    return {"metadata": {"matchId": "JP1_1"}, "info": {"participants": participants}}


def _pframe(pid: int, x: int, y: int, minions: int, jungle: int) -> dict:
    return {
        "participantId": pid,
        "totalGold": 500,
        "position": {"x": x, "y": y},
        "minionsKilled": minions,
        "jungleMinionsKilled": jungle,
    }


def _timeline() -> dict:
    return {
        "metadata": {"matchId": "JP1_1"},
        "info": {
            "frames": [
                {
                    "timestamp": 0,
                    "participantFrames": {
                        "2": _pframe(2, 500, 600, 0, 0),
                        "7": _pframe(7, 14000, 14200, 0, 0),
                        "8": _pframe(8, 13000, 13000, 0, 0),
                    },
                    "events": [],
                },
                {
                    "timestamp": 60_123,
                    "participantFrames": {
                        "2": _pframe(2, 3800, 7900, 2, 4),
                        # position missing for the enemy jungler in this frame
                        "7": {"participantId": 7, "totalGold": 600, "minionsKilled": 0, "jungleMinionsKilled": 5},
                    },
                    "events": [
                        {
                            "type": "CHAMPION_KILL", "timestamp": 50_000,
                            "killerId": 2, "victimId": 8, "assistingParticipantIds": [3],
                            "position": {"x": 7000, "y": 7100},
                        },
                        {
                            "type": "CHAMPION_KILL", "timestamp": 55_000,
                            "killerId": 7, "victimId": 2, "assistingParticipantIds": [],
                            "position": {"x": 7200, "y": 7300},
                        },
                        {
                            "type": "CHAMPION_KILL", "timestamp": 57_000,
                            "killerId": 3, "victimId": 9, "assistingParticipantIds": [2, 5],
                            "position": {"x": 6000, "y": 6100},
                        },
                        {
                            "type": "CHAMPION_KILL", "timestamp": 58_000,
                            "killerId": 6, "victimId": 1, "assistingParticipantIds": [],
                            "position": {"x": 1000, "y": 12000},
                        },
                        {
                            "type": "ELITE_MONSTER_KILL", "timestamp": 334_000,
                            "assistingParticipantIds": [3, 5], "bounty": 0,
                            "killerId": 2, "killerTeamId": 100,
                            "monsterSubType": "CHEMTECH_DRAGON", "monsterType": "DRAGON",
                            "position": {"x": 10086, "y": 4644},
                        },
                        {
                            "type": "ELITE_MONSTER_KILL", "timestamp": 559_000,
                            "assistingParticipantIds": [2], "bounty": 0,
                            "killerId": 3, "killerTeamId": 100,
                            "monsterType": "HORDE",
                            "position": {"x": 4842, "y": 10638},
                        },
                        {
                            "type": "ELITE_MONSTER_KILL", "timestamp": 600_000,
                            "bounty": 0, "killerId": 7, "killerTeamId": 200,
                            "monsterType": "RIFTHERALD",
                            "position": {"x": 4842, "y": 10638},
                        },
                    ],
                },
            ]
        },
    }


def _parse(my_pid: int = 2) -> PlayerStats:
    match = _match(my_pid)
    return RiotClient("k").parse_timeline(
        _timeline(), "JP1_1", "me", my_pid,
        tracked_opponents=resolve_tracked_opponents(match, "me"),
        team_id=resolve_team_id(match, "me"),
    )


class TestResolveTrackedOpponents:
    def test_jungler_tracks_only_enemy_jungler(self):
        assert resolve_tracked_opponents(_match(2), "me") == [
            {"participant_id": 7, "champion": "Champ7", "role": "JUNGLE"},
        ]

    def test_mid_tracks_enemy_jungler_and_mid(self):
        assert [o["participant_id"] for o in resolve_tracked_opponents(_match(3), "me")] == [7, 8]

    def test_bottom_tracks_enemy_jungler_and_bot_pair(self):
        assert [o["participant_id"] for o in resolve_tracked_opponents(_match(4), "me")] == [7, 9, 10]

    def test_red_side_tracks_blue_jungler(self):
        assert [o["participant_id"] for o in resolve_tracked_opponents(_match(8), "me")] == [2, 3]
        assert resolve_team_id(_match(8), "me") == 200


class TestCsTimeline:
    def test_total_cs_is_minions_plus_jungle(self):
        assert _parse().cs_timeline == [
            {"timestamp": 0, "cs": 0},
            {"timestamp": 60, "cs": 6},
        ]

    def test_missing_minions_killed_skips_frame(self):
        timeline = {"info": {"frames": [{
            "timestamp": 0,
            "participantFrames": {"1": {"totalGold": 500, "jungleMinionsKilled": 3}},
            "events": [],
        }]}}
        stats = RiotClient("k").parse_timeline(timeline, "m", "me", 1)
        assert stats.cs_timeline == []
        assert stats.jungle_cs_timeline == [{"timestamp": 0, "jungle_cs": 3}]


class TestOpponentTimelines:
    def test_enemy_jungler_frames(self):
        assert _parse().opponent_timelines == [{
            "participant_id": 7,
            "champion": "Champ7",
            "role": "JUNGLE",
            "frames": [
                {"timestamp": 0, "x": 14000, "y": 14200, "cs": 0, "jungle_cs": 0},
                {"timestamp": 60, "x": None, "y": None, "cs": 5, "jungle_cs": 5},
            ],
        }]

    def test_default_is_empty(self):
        stats = RiotClient("k").parse_timeline(_timeline(), "JP1_1", "me", 2)
        assert stats.opponent_timelines == []


class TestChampionKillEvents:
    def test_only_my_kills_deaths_assists(self):
        assert _parse().champion_kill_events == [
            {"timestamp": 50, "involvement": "killer", "x": 7000, "y": 7100,
             "killer_id": 2, "victim_id": 8, "assisting_participant_ids": [3]},
            {"timestamp": 55, "involvement": "victim", "x": 7200, "y": 7300,
             "killer_id": 7, "victim_id": 2, "assisting_participant_ids": []},
            {"timestamp": 57, "involvement": "assist", "x": 6000, "y": 6100,
             "killer_id": 3, "victim_id": 9, "assisting_participant_ids": [2, 5]},
        ]

    def test_null_assisting_ids(self):
        timeline = {"info": {"frames": [{
            "timestamp": 0,
            "participantFrames": {},
            "events": [{"type": "CHAMPION_KILL", "timestamp": 1000, "killerId": 2, "victimId": 8,
                        "assistingParticipantIds": None}],
        }]}}
        stats = RiotClient("k").parse_timeline(timeline, "m", "me", 2)
        assert stats.kill_timestamps == [1]
        assert stats.champion_kill_events[0]["assisting_participant_ids"] == []
        assert stats.champion_kill_events[0]["x"] is None

    def test_existing_timestamp_lists_unchanged(self):
        stats = _parse()
        assert stats.kill_timestamps == [50]
        assert stats.death_timestamps == [55]
        assert stats.assist_timestamps == [57]


class TestEliteMonsterKills:
    def test_killer_and_team(self):
        assert _parse().elite_monster_kills == [
            {"timestamp": 334, "monster_type": "DRAGON", "monster_sub_type": "CHEMTECH_DRAGON",
             "killer_team_id": 100, "killer_id": 2, "by_my_team": True,
             "killed_by_me": True, "assisted_by_me": False, "x": 10086, "y": 4644},
            {"timestamp": 559, "monster_type": "HORDE", "monster_sub_type": None,
             "killer_team_id": 100, "killer_id": 3, "by_my_team": True,
             "killed_by_me": False, "assisted_by_me": True, "x": 4842, "y": 10638},
            {"timestamp": 600, "monster_type": "RIFTHERALD", "monster_sub_type": None,
             "killer_team_id": 200, "killer_id": 7, "by_my_team": False,
             "killed_by_me": False, "assisted_by_me": False, "x": 4842, "y": 10638},
        ]

    def test_red_side_team_from_participant_id_when_team_id_omitted(self):
        stats = RiotClient("k").parse_timeline(_timeline(), "JP1_1", "me", 7)
        assert [e["by_my_team"] for e in stats.elite_monster_kills] == [False, False, True]
        assert [e["killed_by_me"] for e in stats.elite_monster_kills] == [False, False, True]

    def test_missing_killer_team_id_falls_back_to_killer_id(self):
        timeline = {"info": {"frames": [{
            "timestamp": 0,
            "participantFrames": {},
            "events": [
                {"type": "ELITE_MONSTER_KILL", "timestamp": 1000, "killerId": 7, "monsterType": "DRAGON"},
                {"type": "ELITE_MONSTER_KILL", "timestamp": 2000, "killerId": 0, "monsterType": "DRAGON"},
            ],
        }]}}
        kills = RiotClient("k").parse_timeline(timeline, "m", "me", 2).elite_monster_kills
        assert [(e["killer_team_id"], e["by_my_team"]) for e in kills] == [(200, False), (None, None)]

    def test_neutral_team_despawn_is_not_enemy(self):
        # Real data: a herald nobody took is reported at 19:45 with killerId 0 and killerTeamId 300.
        timeline = {"info": {"frames": [{
            "timestamp": 0,
            "participantFrames": {},
            "events": [{"type": "ELITE_MONSTER_KILL", "timestamp": 1185000, "bounty": 0, "killerId": 0,
                        "killerTeamId": 300, "monsterType": "RIFTHERALD",
                        "position": {"x": 4938, "y": 10383}}],
        }]}}
        kill = RiotClient("k").parse_timeline(timeline, "m", "me", 2).elite_monster_kills[0]
        assert kill["killer_team_id"] == 300
        assert kill["by_my_team"] is None
        assert kill["killed_by_me"] is False

    def test_objective_events_still_carry_raw_event(self):
        elites = [e for e in _parse().objective_events if e["type"] == "ELITE_MONSTER_KILL"]
        assert elites[0]["killerTeamId"] == 100
        assert elites[0]["monsterSubType"] == "CHEMTECH_DRAGON"


def test_new_fields_serialize_to_json():
    dumped = json.loads(json.dumps(_parse().model_dump()))
    for key in ("cs_timeline", "opponent_timelines", "champion_kill_events", "elite_monster_kills"):
        assert key in dumped
