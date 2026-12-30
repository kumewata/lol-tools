"""Tests for Rift Scuttler kills by me and by the enemy jungler.

Field names and int types follow match-v5.ChallengesDto in
https://github.com/MingweiSamuel/riotapi-schema (neither field is required).
"""

from __future__ import annotations

import json

import pytest

from lol_review.models import MatchSummary
from lol_review.riot_client import RiotClient, parse_scuttle_stats

NOT_RECORDED = {"initial": None, "total": None}


def _participant(puuid: str, team_id: int, position: str, **extra) -> dict:
    return {
        "puuid": puuid, "teamId": team_id, "teamPosition": position, "championName": "Talon",
        "kills": 1, "deaths": 1, "assists": 1, "totalMinionsKilled": 1, "neutralMinionsKilled": 1,
        "goldEarned": 1, "totalDamageDealtToChampions": 1, "visionScore": 1, "win": True, **extra,
    }


def _crabs(initial: int, total: int) -> dict:
    return {"challenges": {"initialCrabCount": initial, "scuttleCrabKills": total}}


def _match(*participants: dict) -> dict:
    return {"metadata": {"matchId": "m"}, "info": {
        "participants": list(participants), "gameMode": "CLASSIC", "gameDuration": 1500, "gameCreation": 0,
    }}


FULL_MATCH = _match(
    _participant("ally-mid", 100, "MIDDLE", **_crabs(0, 1)),
    _participant("ally-jg", 100, "JUNGLE", **_crabs(2, 5)),
    _participant("enemy-mid", 200, "MIDDLE", **_crabs(0, 2)),
    _participant("enemy-jg", 200, "JUNGLE", **_crabs(0, 3)),
)


@pytest.mark.parametrize(("puuid", "me", "enemy_jungler"), [
    ("ally-jg", {"initial": 2, "total": 5}, {"initial": 0, "total": 3}),
    ("enemy-jg", {"initial": 0, "total": 3}, {"initial": 2, "total": 5}),
    ("ally-mid", {"initial": 0, "total": 1}, {"initial": 0, "total": 3}),
])
def test_me_and_enemy_jungler(puuid, me, enemy_jungler):
    assert parse_scuttle_stats(FULL_MATCH, puuid) == {"me": me, "enemy_jungler": enemy_jungler}


@pytest.mark.parametrize("extra", [{}, {"challenges": None}, {"challenges": {}}])
def test_missing_values_are_none_not_zero(extra):
    match = _match(
        _participant("me", 100, "JUNGLE", **extra),
        _participant("enemy", 200, "JUNGLE", **_crabs(0, 1)),
    )
    assert parse_scuttle_stats(match, "me") == {
        "me": NOT_RECORDED, "enemy_jungler": {"initial": 0, "total": 1},
    }


def test_no_enemy_jungler():
    # Modes without positions send an empty teamPosition.
    match = _match(_participant("me", 100, "", **_crabs(1, 1)), _participant("enemy", 200, "", **_crabs(1, 1)))
    assert parse_scuttle_stats(match, "me")["enemy_jungler"] == NOT_RECORDED


def test_summary_carries_stats():
    summary = RiotClient("k").parse_match_summary(FULL_MATCH, "ally-jg")
    assert summary.scuttle_stats["me"] == {"initial": 2, "total": 5}


def test_findings_without_scuttle_stats_still_load():
    data = json.loads(RiotClient("k").parse_match_summary(FULL_MATCH, "ally-jg").model_dump_json())
    del data["scuttle_stats"]
    assert MatchSummary.model_validate(data).scuttle_stats is None
