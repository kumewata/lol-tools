"""Matches with AI (bot) participants must not crash `review`.

AI participants carry puuid "BOT" in info.participants and are missing from
metadata.participants, so looking them up there raised ValueError.
"""

from __future__ import annotations

import asyncio
from unittest.mock import AsyncMock, patch

from lol_review import cli
from lol_review.riot_client import RiotClient, is_bot_match, resolve_participant_ids

MY_PUUID = "me-puuid"
POSITIONS = ["TOP", "JUNGLE", "MIDDLE", "BOTTOM", "UTILITY"]


def _participant(pid: int, puuid: str, team_id: int, position: str) -> dict:
    return {
        "participantId": pid,
        "puuid": puuid,
        "teamId": team_id,
        "teamPosition": position,
        "championName": f"Champ{pid}",
        "kills": 1,
        "deaths": 1,
        "assists": 1,
        "totalMinionsKilled": 100,
        "neutralMinionsKilled": 0,
        "goldEarned": 8000,
        "totalDamageDealtToChampions": 10000,
        "visionScore": 10,
        "win": team_id == 100,
    }


def _match(match_id: str, *, bots: bool) -> dict:
    """Ten participants; I am participant 4 (BOTTOM, blue side).

    With bots=True the red side is AI: puuid "BOT" and absent from metadata.
    """
    participants = []
    for i, position in enumerate(POSITIONS):
        pid = i + 1
        participants.append(_participant(pid, MY_PUUID if pid == 4 else f"ally-{pid}", 100, position))
    for i, position in enumerate(POSITIONS):
        pid = i + 6
        participants.append(_participant(pid, "BOT" if bots else f"enemy-{pid}", 200, position))
    metadata_participants = [p["puuid"] for p in participants if p["puuid"] != "BOT"]
    return {
        "metadata": {"matchId": match_id, "participants": metadata_participants},
        "info": {
            "queueId": 400,
            "gameMode": "CLASSIC",
            "gameDuration": 1500,
            "gameCreation": 1_700_000_000_000,
            "gameVersion": "15.1.1",
            "participants": participants,
        },
    }


def _timeline(match_id: str) -> dict:
    return {
        "metadata": {"matchId": match_id},
        "info": {
            "frames": [
                {
                    "timestamp": 60_000,
                    "participantFrames": {"4": {"participantId": 4, "totalGold": 600}},
                    "events": [
                        {"type": "LEVEL_UP", "timestamp": 60_000, "participantId": 9, "level": 2},
                    ],
                }
            ]
        },
    }


class TestIsBotMatch:
    def test_detects_bot_participant(self):
        assert is_bot_match(_match("JP1_1", bots=True)) is True

    def test_regular_match(self):
        assert is_bot_match(_match("JP1_2", bots=False)) is False


class TestResolveParticipantIds:
    def test_bottom_lane_faces_enemy_bottom_and_utility(self):
        pid, opponents = resolve_participant_ids(_match("JP1_2", bots=False), MY_PUUID)
        assert pid == 4
        assert opponents == [9, 10]

    def test_bot_opponents_do_not_raise(self):
        """The original crash: opponent lookup through metadata.participants."""
        pid, opponents = resolve_participant_ids(_match("JP1_1", bots=True), MY_PUUID)
        assert pid == 4
        assert opponents == [9, 10]


class TestReviewSkipsBotMatches:
    def test_bot_match_is_excluded_and_reported(self, capsys):
        matches = {
            "JP1_1": _match("JP1_1", bots=True),
            "JP1_2": _match("JP1_2", bots=False),
        }
        client = RiotClient(api_key="test-api-key")
        client.get_puuid = AsyncMock(return_value=MY_PUUID)
        client.get_item_data = AsyncMock(return_value={})
        client.get_rune_data = AsyncMock(return_value={})
        client.get_match_ids = AsyncMock(return_value=list(matches))
        client.get_match_detail = AsyncMock(side_effect=lambda mid: matches[mid])
        client.get_match_timeline = AsyncMock(side_effect=_timeline)
        client.close = AsyncMock()

        with (
            patch.object(cli, "RiotClient", return_value=client),
            patch.object(cli, "analyze_matches") as analyze,
            patch.object(cli, "generate_report", return_value="out.html"),
        ):
            asyncio.run(cli._generate_report(
                api_key="k", game_name="me", tag_line="JP1",
                count=2, queue_type=None, open_browser=False,
            ))

        _, _, summaries, stats = analyze.call_args.args
        assert [s.match_id for s in summaries] == ["JP1_2"]
        assert [s.match_id for s in stats] == ["JP1_2"]
        assert stats[0].opponent_level_ups[0]["participant_id"] == 9

        out = capsys.readouterr().out
        assert "JP1_1" in out
        assert "AI 戦のためスキップ" in out
        assert "AI 戦 1 件を集計から外しました" in out
