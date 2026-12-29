"""Tests for turret plates, my participant/team IDs and objective totals.

The plate event shape (killerId, laneType, position, teamId, timestamp, type) follows
Riot's sample timeline: https://gist.github.com/RiotTuxedo/ab04ac027546f711ce820faed394295b
"""

from __future__ import annotations

import json

import pytest

from lol_review.models import MatchSummary, PlayerStats
from lol_review.riot_client import RiotClient, parse_objective_stats


def _plate(**overrides) -> dict:
    return {
        "type": "TURRET_PLATE_DESTROYED", "timestamp": 341_569, "killerId": 0,
        "laneType": "MID_LANE", "position": {"x": 5846, "y": 6396}, "teamId": 100,
        **overrides,
    }


def _stats(*events: dict, my_pid: int = 2) -> PlayerStats:
    timeline = {"info": {"frames": [{"timestamp": 0, "participantFrames": {}, "events": list(events)}]}}
    return RiotClient("k").parse_timeline(timeline, "m", "me", my_pid)


RED_BOT_OUTER = {"laneType": "BOT_LANE", "position": {"x": 13866, "y": 4505}, "teamId": 200}


class TestTurretPlateEvents:
    def test_plate_i_took_from_enemy_turret(self):
        event = _plate(timestamp=690_500, killerId=2, **RED_BOT_OUTER)
        assert _stats(event).turret_plate_events == [{
            "timestamp": 690, "lane": "BOT_LANE", "tower_type": "OUTER_TURRET",
            "tower_team_id": 200, "by_my_team": True, "killer_id": 2, "killed_by_me": True,
            "assisting_participant_ids": None, "x": 13866, "y": 4505,
        }]

    @pytest.mark.parametrize(("my_pid", "by_my_team"), [(2, False), (7, True)])
    def test_side_is_relative_to_my_team(self, my_pid, by_my_team):
        [plate] = _stats(_plate(), my_pid=my_pid).turret_plate_events
        assert plate["tower_team_id"] == 100
        assert plate["by_my_team"] is by_my_team

    @pytest.mark.parametrize("killer", [{"killerId": 0}, {"killerId": None}])
    def test_unattributed_plate_does_not_claim_i_was_not_the_killer(self, killer):
        assert _stats(_plate(**killer)).turret_plate_events[0]["killed_by_me"] is None

    def test_plate_taken_by_someone_else(self):
        assert _stats(_plate(killerId=3, **RED_BOT_OUTER)).turret_plate_events[0]["killed_by_me"] is False

    def test_position_wins_over_team_id(self):
        [plate] = _stats(_plate(teamId=200)).turret_plate_events
        assert plate["tower_team_id"] == 100

    @pytest.mark.parametrize("position", [None, {"x": 7400, "y": 7400}])
    def test_unknown_position_falls_back_to_team_id(self, position):
        [plate] = _stats(_plate(position=position)).turret_plate_events
        assert (plate["tower_type"], plate["tower_team_id"], plate["by_my_team"]) == (None, 100, False)

    def test_owner_unknown(self):
        [plate] = _stats({"type": "TURRET_PLATE_DESTROYED", "timestamp": 1000}).turret_plate_events
        assert plate["tower_team_id"] is None
        assert plate["by_my_team"] is None

    def test_assists_are_kept_when_sent(self):
        [plate] = _stats(_plate(assistingParticipantIds=[2, 3])).turret_plate_events
        assert plate["assisting_participant_ids"] == [2, 3]

    def test_inner_turret_plate(self):
        [plate] = _stats(_plate(position={"x": 9767, "y": 10113}, teamId=200)).turret_plate_events
        assert plate["tower_type"] == "INNER_TURRET"

    def test_plates_stay_out_of_objective_events(self):
        # lol_coach and lol_vod_analyzer count objective_events as kills.
        stats = _stats(_plate())
        assert stats.objective_events == []
        assert len(stats.turret_plate_events) == 1


def test_my_ids():
    stats = _stats(my_pid=7)
    assert (stats.participant_id, stats.team_id) == (7, 200)
    assert stats.turret_plate_events == []


class TestObjectiveStats:
    def test_values(self):
        assert parse_objective_stats({
            "damageDealtToTurrets": 3200, "damageDealtToEpicMonsters": 21000,
            "turretKills": 1, "turretTakedowns": 3, "objectivesStolen": 1,
            "objectivesStolenAssists": 0, "challenges": {"turretPlatesTaken": 4},
        }) == {
            "damage_to_turrets": 3200, "damage_to_epic_monsters": 21000,
            "turret_kills": 1, "turret_takedowns": 3, "turret_plates_taken": 4,
            "objectives_stolen": 1, "objectives_stolen_assists": 0,
        }

    @pytest.mark.parametrize("participant", [{}, {"challenges": None}])
    def test_missing_values_are_none_not_zero(self, participant):
        assert set(parse_objective_stats(participant).values()) == {None}

    def test_summary_carries_stats(self):
        participant = {
            "puuid": "me", "teamId": 100, "championName": "Talon", "kills": 1, "deaths": 1,
            "assists": 1, "totalMinionsKilled": 1, "neutralMinionsKilled": 1, "goldEarned": 1,
            "totalDamageDealtToChampions": 1, "visionScore": 1, "win": True, "turretTakedowns": 2,
        }
        match = {"metadata": {"matchId": "m"}, "info": {
            "participants": [participant], "gameMode": "CLASSIC", "gameDuration": 1500, "gameCreation": 0,
        }}
        summary = RiotClient("k").parse_match_summary(match, "me")
        assert summary.objective_stats["turret_takedowns"] == 2


def test_findings_without_new_fields_still_load():
    stats = json.loads(_stats().model_dump_json())
    for key in ("turret_plate_events", "participant_id", "team_id"):
        del stats[key]
    loaded = PlayerStats.model_validate(stats)
    # None means "not recorded"; [] would claim that no plate fell.
    assert loaded.turret_plate_events is None
    assert loaded.participant_id is None
    assert MatchSummary.model_fields["objective_stats"].default is None
