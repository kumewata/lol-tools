"""Pydantic data models for LoL match review."""

from __future__ import annotations

from typing import Any

from pydantic import BaseModel, Field, computed_field


class MatchSummary(BaseModel):
    """Summary of a single match."""

    match_id: str
    champion: str
    kills: int = Field(ge=0)
    deaths: int = Field(ge=0)
    assists: int = Field(ge=0)
    cs: int = Field(ge=0)
    gold_earned: int = Field(ge=0)
    total_damage_dealt: int = Field(ge=0)
    vision_score: int = Field(ge=0)
    win: bool
    game_mode: str
    queue_type: str
    game_duration_seconds: int = Field(gt=0)
    timestamp_ms: int = Field(ge=0)
    role: str = ""  # TOP, JUNGLE, MIDDLE, BOTTOM, UTILITY
    lane_opponents: list[str] = []  # 対面チャンピオン（BOT/UTILITYは2人）
    ally_team: list[str] = []  # 味方チャンピオン一覧
    enemy_team: list[str] = []  # 敵チャンピオン一覧
    kill_participation: float = 0.0  # (K+A) / チーム全キル
    damage_physical: int = Field(default=0, ge=0)
    damage_magical: int = Field(default=0, ge=0)
    damage_true: int = Field(default=0, ge=0)
    game_version: str = ""
    # 自分のルーン（participant.perks）。古い findings や perks の無い試合は None:
    # {"keystone": {"id": int, "name": str|None, "name_ja": str|None}|None,
    #  "primary_style": {...}|None, "sub_style": {...}|None,
    #  "primary_selections": [{...}], "sub_selections": [{...}],  # primary_selections[0] がキーストーン
    #  "stat_shards": {"offense": int|None, "flex": int|None, "defense": int|None}}  # ID のみ
    runes: dict[str, Any] | None = None
    # 自分のオブジェクト関連の試合合計。古い findings は None。Riot の応答に無い値も None:
    # {"damage_to_turrets", "damage_to_epic_monsters", "turret_kills", "turret_takedowns",
    #  "turret_plates_taken", "objectives_stolen", "objectives_stolen_assists"}: int|None
    objective_stats: dict[str, Any] | None = None
    # リフトスカトルを倒した数。古い findings は None。Riot の応答に無い値も None（0 は「取れなかった」）:
    # {"me": {"initial": int|None (最初に湧く 2 匹のうち), "total": int|None (試合合計)},
    #  "enemy_jungler": {同じ形。相手 JG が分からなければ両方 None}}
    scuttle_stats: dict[str, Any] | None = None

    @computed_field  # type: ignore[misc]
    @property
    def kda(self) -> float:
        """(kills + assists) / deaths; infinity when deaths == 0."""
        if self.deaths == 0:
            return float("inf")
        return (self.kills + self.assists) / self.deaths

    @computed_field  # type: ignore[misc]
    @property
    def cs_per_min(self) -> float:
        """CS per minute."""
        minutes = self.game_duration_seconds / 60
        return self.cs / minutes


class PlayerStats(BaseModel):
    """Timeline data for a single match."""

    match_id: str
    gold_timeline: list[int]
    gold_diff_timeline: list[int]
    position_timeline: list[dict[str, Any]] = []  # {"timestamp": int, "x": int, "y": int}
    jungle_cs_timeline: list[dict[str, Any]] = []  # {"timestamp": int, "jungle_cs": int}
    kill_timestamps: list[int]
    death_timestamps: list[int]
    assist_timestamps: list[int]
    objective_events: list[dict[str, Any]]
    item_purchases: list[dict[str, Any]]  # {"item_id": int, "timestamp": int, "item_name": str}
    skill_level_ups: list[dict[str, Any]] = []  # {"timestamp": int, "skill": "Q/W/E/R", "type": str}
    level_ups: list[dict[str, Any]] = []  # {"timestamp": int, "level": int}
    opponent_level_ups: list[dict[str, Any]] = []  # {"timestamp": int, "level": int, "participant_id": int}
    # {"timestamp": int, "cs": int}  cs = minionsKilled + jungleMinionsKilled
    cs_timeline: list[dict[str, Any]] = []
    # 相手 JG とレーン対面の 1 分ごとの値:
    # {"participant_id": int, "champion": str, "role": str,
    #  "frames": [{"timestamp": int, "x": int|None, "y": int|None, "cs": int|None, "jungle_cs": int|None}]}
    opponent_timelines: list[dict[str, Any]] = []
    # 自分が関わった CHAMPION_KILL:
    # {"timestamp": int, "involvement": "killer"|"assist"|"victim", "x": int|None, "y": int|None,
    #  "killer_id": int, "victim_id": int, "assisting_participant_ids": list[int]}
    champion_kill_events: list[dict[str, Any]] = []
    # 全 ELITE_MONSTER_KILL:
    # {"timestamp": int, "monster_type": str, "monster_sub_type": str|None, "killer_team_id": int|None,
    #  "killer_id": int|None, "by_my_team": bool|None (チーム不明、または killer_team_id 300 = 誰も取らずに消えたなら None), "killed_by_me": bool, "assisted_by_me": bool,
    #  "x": int|None, "y": int|None}
    elite_monster_kills: list[dict[str, Any]] = []
    # 自分の参加者番号（1〜10）とチーム番号（100/200）。古い findings は None
    participant_id: int | None = None
    team_id: int | None = None
    # 両チームの TURRET_PLATE_DESTROYED。古い findings は None（[] は「プレートが 1 枚も壊れなかった」）:
    # {"timestamp": int, "lane": "TOP_LANE"|"MID_LANE"|"BOT_LANE"|None,
    #  "tower_type": "OUTER_TURRET"|"INNER_TURRET"|"BASE_TURRET"|None (座標から判定),
    #  "tower_team_id": int|None (タワーの持ち主), "by_my_team": bool|None (相手タワーのプレートなら True),
    #  "killer_id": int|None, "killed_by_me": bool|None (killer_id が 0 か無いなら None),
    #  "assisting_participant_ids": list[int]|None (Riot が送らなければ None), "x": int|None, "y": int|None}
    turret_plate_events: list[dict[str, Any]] | None = None


class ChampionStats(BaseModel):
    """Aggregated statistics for a single champion."""

    champion: str
    games: int = Field(ge=0)
    wins: int = Field(ge=0)
    win_rate: float
    avg_kda: float
    avg_cs_per_min: float

    @classmethod
    def from_matches(cls, champion: str, matches: list[MatchSummary]) -> "ChampionStats":
        """Aggregate stats from a list of MatchSummary objects.

        Only matches whose champion field equals `champion` are used.
        """
        filtered = [m for m in matches if m.champion == champion]
        games = len(filtered)
        wins = sum(1 for m in filtered if m.win)
        win_rate = wins / games if games > 0 else 0.0

        kdas = [m.kda for m in filtered]
        if any(k == float("inf") for k in kdas):
            avg_kda = float("inf")
        else:
            avg_kda = sum(kdas) / games if games > 0 else 0.0

        avg_cs_per_min = (
            sum(m.cs_per_min for m in filtered) / games if games > 0 else 0.0
        )

        return cls(
            champion=champion,
            games=games,
            wins=wins,
            win_rate=win_rate,
            avg_kda=avg_kda,
            avg_cs_per_min=avg_cs_per_min,
        )


class AnalysisResult(BaseModel):
    """Full analysis result for a summoner."""

    summoner_name: str
    tag_line: str
    total_games: int = Field(ge=0)
    wins: int = Field(ge=0)
    losses: int = Field(ge=0)
    win_rate: float
    avg_kda: float
    avg_cs_per_min: float
    matches: list[MatchSummary]
    champion_stats: list[ChampionStats]
    player_stats: list[PlayerStats]
    game_duration_analysis: list[dict[str, Any]] = []  # [{"label": "~20min", "games": 3, "wins": 2, "win_rate": 0.67}]
