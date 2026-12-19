"""Tests for per-match runes (participant.perks)."""

from __future__ import annotations

import asyncio
from unittest.mock import AsyncMock, MagicMock, patch

from lol_review.models import MatchSummary
from lol_review.riot_client import RiotClient, build_rune_names, parse_runes

# Excerpt of Data Dragon runesReforged.json (16.24.1): IDs and names as published.
TREES_EN = [
    {"id": 8100, "key": "Domination", "name": "Domination", "slots": [
        {"runes": [{"id": 8112, "key": "Electrocute", "name": "Electrocute"}]},
        {"runes": [{"id": 8143, "key": "SuddenImpact", "name": "Sudden Impact"}]},
    ]},
    {"id": 8000, "key": "Precision", "name": "Precision", "slots": [
        {"runes": [{"id": 8021, "key": "FleetFootwork", "name": "Fleet Footwork"}]},
        {"runes": [{"id": 9111, "key": "Triumph", "name": "Triumph"}]},
    ]},
]
TREES_JA = [
    {"id": 8100, "key": "Domination", "name": "覇道", "slots": [
        {"runes": [{"id": 8112, "key": "Electrocute", "name": "電撃"}]},
        {"runes": [{"id": 8143, "key": "SuddenImpact", "name": "サドンインパクト"}]},
    ]},
    {"id": 8000, "key": "Precision", "name": "栄華", "slots": [
        {"runes": [{"id": 8021, "key": "FleetFootwork", "name": "フリートフットワーク"}]},
        {"runes": [{"id": 9111, "key": "Triumph", "name": "凱旋"}]},
    ]},
]


def _perks() -> dict:
    """match-v5 ParticipantDto.perks (PerksDto)."""
    return {
        "statPerks": {"defense": 5011, "flex": 5008, "offense": 5005},
        "styles": [
            {"description": "primaryStyle", "style": 8100, "selections": [
                {"perk": 8112, "var1": 0, "var2": 0, "var3": 0},
                {"perk": 8143, "var1": 0, "var2": 0, "var3": 0},
            ]},
            {"description": "subStyle", "style": 8000, "selections": [
                {"perk": 9111, "var1": 0, "var2": 0, "var3": 0},
            ]},
        ],
    }


class TestBuildRuneNames:
    def test_maps_runes_and_trees_in_both_languages(self):
        names = build_rune_names(TREES_EN, TREES_JA)
        assert names[8112] == {"name": "Electrocute", "name_ja": "電撃"}
        assert names[8021] == {"name": "Fleet Footwork", "name_ja": "フリートフットワーク"}
        assert names[8100] == {"name": "Domination", "name_ja": "覇道"}


class TestParseRunes:
    def test_keystone_styles_selections_and_shards(self):
        runes = parse_runes(_perks(), build_rune_names(TREES_EN, TREES_JA))
        assert runes["keystone"] == {"id": 8112, "name": "Electrocute", "name_ja": "電撃"}
        assert runes["primary_style"]["id"] == 8100
        assert runes["sub_style"] == {"id": 8000, "name": "Precision", "name_ja": "栄華"}
        assert [r["id"] for r in runes["primary_selections"]] == [8112, 8143]
        assert [r["id"] for r in runes["sub_selections"]] == [9111]
        assert runes["stat_shards"] == {"offense": 5005, "flex": 5008, "defense": 5011}

    def test_without_names_keeps_ids(self):
        runes = parse_runes(_perks())
        assert runes["keystone"] == {"id": 8112, "name": None, "name_ja": None}

    def test_style_order_does_not_matter(self):
        perks = _perks()
        perks["styles"].reverse()
        assert parse_runes(perks)["keystone"]["id"] == 8112

    def test_missing_perks_is_none(self):
        assert parse_runes(None) is None
        assert parse_runes({"styles": []}) is None


def _match(perks: dict | None) -> dict:
    me = {
        "puuid": "me", "championName": "Talon", "kills": 5, "deaths": 2, "assists": 3,
        "totalMinionsKilled": 20, "neutralMinionsKilled": 150, "goldEarned": 12000,
        "totalDamageDealtToChampions": 20000, "visionScore": 30, "win": True,
        "teamId": 100, "teamPosition": "JUNGLE",
    }
    if perks is not None:
        me["perks"] = perks
    return {
        "metadata": {"matchId": "JP1_1"},
        "info": {"queueId": 400, "gameMode": "CLASSIC", "gameDuration": 1800,
                 "gameCreation": 1700000000000, "participants": [me]},
    }


class TestParseMatchSummaryRunes:
    def test_runes_saved_on_summary(self):
        client = RiotClient(api_key="k")
        summary = client.parse_match_summary(
            _match(_perks()), "me", rune_data=build_rune_names(TREES_EN, TREES_JA)
        )
        assert summary.runes["keystone"]["name"] == "Electrocute"
        assert summary.model_dump()["runes"]["keystone"]["name_ja"] == "電撃"

    def test_old_match_without_perks(self):
        client = RiotClient(api_key="k")
        assert client.parse_match_summary(_match(None), "me").runes is None

    def test_old_findings_without_runes_still_load(self):
        data = RiotClient(api_key="k").parse_match_summary(_match(None), "me").model_dump()
        del data["runes"]
        data.pop("kda")
        data.pop("cs_per_min")
        assert MatchSummary(**data).runes is None


class TestGetRuneData:
    def test_fetches_en_and_ja(self):
        client = RiotClient(api_key="k")
        responses = {
            "https://ddragon.leagueoflegends.com/api/versions.json": ["16.24.1"],
            "https://ddragon.leagueoflegends.com/cdn/16.24.1/data/en_US/runesReforged.json": TREES_EN,
            "https://ddragon.leagueoflegends.com/cdn/16.24.1/data/ja_JP/runesReforged.json": TREES_JA,
        }

        async def fake_request(method, url, **kwargs):
            resp = MagicMock()
            resp.json.return_value = responses[url]
            return resp

        with patch.object(client, "_request", AsyncMock(side_effect=fake_request)):
            names = asyncio.run(client.get_rune_data())
        assert names[8021]["name_ja"] == "フリートフットワーク"
