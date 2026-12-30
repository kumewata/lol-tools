"""Riot API client using httpx."""

from __future__ import annotations

import asyncio
from urllib.parse import quote
from typing import Optional

import httpx

from lol_review.models import MatchSummary, PlayerStats

CONTROL_WARD_IDS = {2055, 2056, 2139}  # Control Ward and variants


def _classify_item(info: dict, item_id: int = 0) -> str:
    """Classify an item based on Data Dragon metadata."""
    tags = info.get("tags", [])
    name = info.get("name", "")
    if "Trinket" in tags or item_id in CONTROL_WARD_IDS or "ワード" in name:
        return "ward"
    if info.get("consumed"):
        return "consumable"
    has_from = "from" in info
    has_into = "into" in info
    if "Boots" in tags and has_from:
        return "boots"
    if has_from and not has_into:
        return "completed"
    if has_from and has_into:
        return "component"
    if not has_from and has_into:
        return "component"
    return "component"


BOT_PUUID = "BOT"  # AI participants in Co-op vs AI; absent from metadata.participants
BOT_LANE_ROLES = {"BOTTOM", "UTILITY"}  # bot lane is 2v2


def is_bot_match(match_data: dict) -> bool:
    """Whether any participant is an AI (Co-op vs AI and similar)."""
    return any(p.get("puuid") == BOT_PUUID for p in match_data["info"]["participants"])


def resolve_participant_ids(match_data: dict, puuid: str) -> tuple[int, list[int]]:
    """Return (my participant ID, lane opponent participant IDs) for timeline lookups.

    IDs come from info.participants rather than metadata.participants, which
    omits AI participants.
    """
    participants = match_data["info"]["participants"]
    ids = [p.get("participantId", i + 1) for i, p in enumerate(participants)]
    me_index = next(i for i, p in enumerate(participants) if p["puuid"] == puuid)
    me = participants[me_index]
    my_role = me.get("teamPosition", "")
    is_bot_lane = my_role in BOT_LANE_ROLES
    opponent_ids = []
    for pid, p in zip(ids, participants):
        if p["teamId"] == me["teamId"]:
            continue
        p_role = p.get("teamPosition", "")
        if (is_bot_lane and p_role in BOT_LANE_ROLES) or p_role == my_role:
            opponent_ids.append(pid)
    return ids[me_index], opponent_ids


def resolve_team_id(match_data: dict, puuid: str) -> int:
    """Return my teamId (100 or 200)."""
    return next(p["teamId"] for p in match_data["info"]["participants"] if p["puuid"] == puuid)


def resolve_tracked_opponents(match_data: dict, puuid: str) -> list[dict]:
    """Return the enemy jungler and lane opponents whose per-minute frames are kept.

    Each entry is {"participant_id", "champion", "role"}. For a jungler the lane
    opponent is the enemy jungler, so the list has one entry.
    """
    participants = match_data["info"]["participants"]
    _, lane_opponent_ids = resolve_participant_ids(match_data, puuid)
    my_team = resolve_team_id(match_data, puuid)
    tracked = []
    for i, p in enumerate(participants):
        pid = p.get("participantId", i + 1)
        if p["teamId"] == my_team:
            continue
        if pid in lane_opponent_ids or p.get("teamPosition") == "JUNGLE":
            tracked.append({
                "participant_id": pid,
                "champion": p.get("championName", ""),
                "role": p.get("teamPosition", ""),
            })
    return tracked


def _xy(position: object) -> tuple[int | None, int | None]:
    if isinstance(position, dict):
        x, y = position.get("x"), position.get("y")
        if isinstance(x, int) and isinstance(y, int):
            return x, y
    return None, None


def _total_cs(participant_frame: dict) -> int | None:
    minions = participant_frame.get("minionsKilled")
    jungle = participant_frame.get("jungleMinionsKilled")
    if isinstance(minions, int) and isinstance(jungle, int):
        return minions + jungle
    return None


# Summoner's Rift turrets that have plates: (owner teamId, towerType, x, y).
# Coordinates and types are those of BUILDING_KILL in real matches (patches 16.22-16.24).
_PLATED_TURRETS = (
    (100, "OUTER_TURRET", 981, 10441),
    (100, "INNER_TURRET", 1512, 6699),
    (100, "BASE_TURRET", 1169, 4287),
    (100, "OUTER_TURRET", 5846, 6396),
    (100, "INNER_TURRET", 5048, 4812),
    (100, "BASE_TURRET", 3651, 3696),
    (100, "OUTER_TURRET", 10504, 1029),
    (100, "INNER_TURRET", 6919, 1483),
    (100, "BASE_TURRET", 4281, 1253),
    (200, "OUTER_TURRET", 4318, 13875),
    (200, "INNER_TURRET", 7943, 13411),
    (200, "BASE_TURRET", 10481, 13650),
    (200, "OUTER_TURRET", 8955, 8510),
    (200, "INNER_TURRET", 9767, 10113),
    (200, "BASE_TURRET", 11134, 11207),
    (200, "OUTER_TURRET", 13866, 4505),
    (200, "INNER_TURRET", 13327, 8226),
    (200, "BASE_TURRET", 13624, 10572),
)
_TURRET_MATCH_RADIUS = 300  # reported coordinates of one turret differ by up to ~15


def _turret_at(x: int | None, y: int | None) -> tuple[int | None, str | None]:
    """Return (owner teamId, towerType) of the turret at a position, or (None, None)."""
    if x is None or y is None:
        return None, None
    for owner, tower_type, tx, ty in _PLATED_TURRETS:
        if abs(x - tx) <= _TURRET_MATCH_RADIUS and abs(y - ty) <= _TURRET_MATCH_RADIUS:
            return owner, tower_type
    return None, None


def _parse_plate_event(event: dict, participant_id: int, team_id: int) -> dict:
    """Convert a TURRET_PLATE_DESTROYED event.

    teamId is the turret's owner, as in BUILDING_KILL. The position decides the
    owner when it matches a known turret, because it does not depend on that reading.
    """
    x, y = _xy(event.get("position"))
    owner, tower_type = _turret_at(x, y)
    if owner is None and event.get("teamId") in (100, 200):
        owner = event["teamId"]
    killer_id = event.get("killerId")
    has_killer = isinstance(killer_id, int) and 1 <= killer_id <= 10
    return {
        "timestamp": event.get("timestamp", 0) // 1000,
        "lane": event.get("laneType"),
        "tower_type": tower_type,
        "tower_team_id": owner,
        "by_my_team": owner != team_id if owner is not None else None,
        "killer_id": killer_id,
        # killerId 0 names no champion, so it does not prove I was not involved.
        "killed_by_me": killer_id == participant_id if has_killer else None,
        "assisting_participant_ids": event.get("assistingParticipantIds"),
        "x": x,
        "y": y,
    }


def parse_objective_stats(participant: dict) -> dict[str, int | None]:
    """Extract my end-of-game objective totals from a match-v5 ParticipantDto."""
    challenges = participant.get("challenges")
    if not isinstance(challenges, dict):
        challenges = {}
    return {
        "damage_to_turrets": participant.get("damageDealtToTurrets"),
        "damage_to_epic_monsters": participant.get("damageDealtToEpicMonsters"),
        "turret_kills": participant.get("turretKills"),
        "turret_takedowns": participant.get("turretTakedowns"),
        "turret_plates_taken": challenges.get("turretPlatesTaken"),
        "objectives_stolen": participant.get("objectivesStolen"),
        "objectives_stolen_assists": participant.get("objectivesStolenAssists"),
    }


def _scuttle_kills(participant: dict | None) -> dict[str, int | None]:
    challenges = (participant or {}).get("challenges")
    if not isinstance(challenges, dict):
        challenges = {}
    return {
        "initial": challenges.get("initialCrabCount"),
        "total": challenges.get("scuttleCrabKills"),
    }


def parse_scuttle_stats(match_data: dict, puuid: str) -> dict[str, dict[str, int | None]]:
    """Extract Rift Scuttler kills by me and by the enemy jungler from match detail JSON."""
    participants = match_data["info"]["participants"]
    me = next(p for p in participants if p["puuid"] == puuid)
    enemy_jungler = next(
        (
            p for p in participants
            if p["teamId"] != me["teamId"] and p.get("teamPosition") == "JUNGLE"
        ),
        None,
    )
    return {"me": _scuttle_kills(me), "enemy_jungler": _scuttle_kills(enemy_jungler)}


def build_rune_names(trees_en: list[dict], trees_ja: list[dict]) -> dict[int, dict[str, str]]:
    """Map rune and rune-tree IDs to {"name", "name_ja"} from runesReforged.json (en_US / ja_JP)."""
    names: dict[int, dict[str, str]] = {}

    def _walk(trees: list[dict], field: str) -> None:
        for tree in trees:
            names.setdefault(tree["id"], {})[field] = tree.get("name", "")
            for slot in tree.get("slots", []):
                for rune in slot.get("runes", []):
                    names.setdefault(rune["id"], {})[field] = rune.get("name", "")

    _walk(trees_en, "name")
    _walk(trees_ja, "name_ja")
    return names


def _rune_entry(rune_id: int | None, rune_names: dict[int, dict[str, str]]) -> dict | None:
    if not isinstance(rune_id, int):
        return None
    names = rune_names.get(rune_id, {})
    return {"id": rune_id, "name": names.get("name"), "name_ja": names.get("name_ja")}


def parse_runes(perks: object, rune_names: dict[int, dict[str, str]] | None = None) -> dict | None:
    """Extract my runes from a match-v5 ParticipantDto.perks.

    Returns None when perks is missing. Keystone is the first selection of the
    primary style. Stat shards are kept as IDs: runesReforged.json has no names for them.
    """
    if not isinstance(perks, dict):
        return None
    styles = [s for s in perks.get("styles") or [] if isinstance(s, dict)]
    if not styles:
        return None
    rune_names = rune_names or {}
    primary = next((s for s in styles if s.get("description") == "primaryStyle"), styles[0])
    sub = next(
        (s for s in styles if s.get("description") == "subStyle"),
        next((s for s in styles if s is not primary), None),
    )

    def _selections(style: dict | None) -> list[dict]:
        if style is None:
            return []
        return [
            entry
            for sel in style.get("selections") or []
            if isinstance(sel, dict) and (entry := _rune_entry(sel.get("perk"), rune_names))
        ]

    primary_selections = _selections(primary)
    stat = perks.get("statPerks") if isinstance(perks.get("statPerks"), dict) else {}
    return {
        "keystone": primary_selections[0] if primary_selections else None,
        "primary_style": _rune_entry(primary.get("style"), rune_names),
        "sub_style": _rune_entry(sub.get("style"), rune_names) if sub else None,
        "primary_selections": primary_selections,
        "sub_selections": _selections(sub),
        "stat_shards": {k: stat.get(k) for k in ("offense", "flex", "defense")},
    }


ACCOUNT_BASE = "https://asia.api.riotgames.com"
MATCH_BASE = "https://asia.api.riotgames.com"

REQUEST_INTERVAL = 0.06  # seconds between requests


class RiotClient:
    """Async client for Riot Games API."""

    def __init__(self, api_key: str) -> None:
        self._api_key = api_key
        self._client = httpx.AsyncClient(
            timeout=30.0,
            headers={"X-Riot-Token": api_key},
        )
        self._last_request_time: float = 0.0

    async def close(self) -> None:
        """Close the underlying httpx client."""
        await self._client.aclose()

    async def _request(self, method: str, url: str, **kwargs) -> httpx.Response:
        """Make a rate-limited request, retrying once on 429."""
        loop = asyncio.get_running_loop()
        now = loop.time()
        elapsed = now - self._last_request_time
        if elapsed < REQUEST_INTERVAL:
            await asyncio.sleep(REQUEST_INTERVAL - elapsed)

        response = await self._client.request(method, url, **kwargs)
        self._last_request_time = asyncio.get_running_loop().time()

        if response.status_code == 429:
            retry_after = float(response.headers.get("Retry-After", "1"))
            await asyncio.sleep(retry_after)
            response = await self._client.request(method, url, **kwargs)
            self._last_request_time = asyncio.get_running_loop().time()

        response.raise_for_status()
        return response

    # ------------------------------------------------------------------
    # Public API methods
    # ------------------------------------------------------------------

    async def get_puuid(self, game_name: str, tag_line: str) -> str:
        """Return the PUUID for the given Riot ID."""
        encoded_name = quote(game_name, safe="")
        encoded_tag = quote(tag_line, safe="")
        url = f"{ACCOUNT_BASE}/riot/account/v1/accounts/by-riot-id/{encoded_name}/{encoded_tag}"
        response = await self._request("GET", url)
        return response.json()["puuid"]

    async def get_match_ids(
        self,
        puuid: str,
        count: int = 20,
        queue_type: Optional[int] = None,
    ) -> list[str]:
        """Return a list of match IDs for the given PUUID."""
        url = f"{MATCH_BASE}/lol/match/v5/matches/by-puuid/{puuid}/ids"
        params: dict = {"count": count}
        if queue_type is not None:
            params["queue"] = queue_type
        response = await self._request("GET", url, params=params)
        return response.json()

    async def get_match_detail(self, match_id: str) -> dict:
        """Return full match detail JSON."""
        url = f"{MATCH_BASE}/lol/match/v5/matches/{match_id}"
        response = await self._request("GET", url)
        return response.json()

    async def get_match_timeline(self, match_id: str) -> dict:
        """Return match timeline JSON."""
        url = f"{MATCH_BASE}/lol/match/v5/matches/{match_id}/timeline"
        response = await self._request("GET", url)
        return response.json()

    async def get_item_data(self) -> dict[int, dict[str, str]]:
        """Fetch item ID -> {name, type} mapping from Data Dragon."""
        # Get latest version
        resp = await self._request(
            "GET", "https://ddragon.leagueoflegends.com/api/versions.json"
        )
        version = resp.json()[0]
        # Get item data
        resp = await self._request(
            "GET",
            f"https://ddragon.leagueoflegends.com/cdn/{version}/data/ja_JP/item.json",
        )
        items = resp.json()["data"]
        result: dict[int, dict[str, str]] = {}
        for item_id_str, info in items.items():
            item_id = int(item_id_str)
            name = info.get("name", f"Item {item_id}")
            item_type = _classify_item(info, item_id)
            result[item_id] = {"name": name, "type": item_type}
        return result

    async def get_rune_data(self) -> dict[int, dict[str, str]]:
        """Fetch rune / rune-tree ID -> {name, name_ja} from Data Dragon runesReforged.json."""
        resp = await self._request(
            "GET", "https://ddragon.leagueoflegends.com/api/versions.json"
        )
        version = resp.json()[0]
        base = f"https://ddragon.leagueoflegends.com/cdn/{version}/data"
        trees_en = (await self._request("GET", f"{base}/en_US/runesReforged.json")).json()
        trees_ja = (await self._request("GET", f"{base}/ja_JP/runesReforged.json")).json()
        return build_rune_names(trees_en, trees_ja)

    # ------------------------------------------------------------------
    # Parsing helpers
    # ------------------------------------------------------------------

    def parse_match_summary(
        self,
        match_data: dict,
        puuid: str,
        rune_data: dict[int, dict[str, str]] | None = None,
    ) -> MatchSummary:
        """Extract a MatchSummary for the given PUUID from match detail JSON.

        rune_data: from get_rune_data; rune names stay None when omitted.
        """
        info = match_data["info"]
        match_id: str = match_data["metadata"]["matchId"]

        try:
            participant = next(
                p for p in info["participants"] if p["puuid"] == puuid
            )
        except StopIteration:
            raise ValueError(
                f"Participant with puuid={puuid!r} not found in match {match_id!r}"
            )

        cs = participant["totalMinionsKilled"] + participant["neutralMinionsKilled"]
        queue_type = str(info.get("queueId", ""))
        game_version = info.get("gameVersion", "")

        # Kill participation: (K+A) / team total kills
        my_team_id = participant["teamId"]
        team_kills = sum(
            p["kills"] for p in info["participants"] if p["teamId"] == my_team_id
        )
        my_ka = participant["kills"] + participant["assists"]
        kill_participation = my_ka / team_kills if team_kills > 0 else 0.0

        # Damage breakdown
        damage_physical = participant.get("physicalDamageDealtToChampions", 0)
        damage_magical = participant.get("magicDamageDealtToChampions", 0)
        damage_true = participant.get("trueDamageDealtToChampions", 0)

        # Team compositions and lane opponents
        my_role = participant.get("teamPosition", "")
        ally_team = []
        enemy_team = []
        lane_opponents = []
        # Bot lane is 2v2: BOTTOM and UTILITY face each other as a pair
        bot_lane_roles = {"BOTTOM", "UTILITY"}
        is_bot_lane = my_role in bot_lane_roles
        for p in info["participants"]:
            if p["puuid"] == puuid:
                continue
            if p["teamId"] == my_team_id:
                ally_team.append(p["championName"])
            else:
                enemy_team.append(p["championName"])
                p_role = p.get("teamPosition", "")
                if my_role and is_bot_lane:
                    # Bot lane: opponent is both enemy BOTTOM and UTILITY
                    if p_role in bot_lane_roles:
                        lane_opponents.append(p["championName"])
                elif my_role and p_role == my_role:
                    lane_opponents.append(p["championName"])

        return MatchSummary(
            match_id=match_id,
            champion=participant["championName"],
            kills=participant["kills"],
            deaths=participant["deaths"],
            assists=participant["assists"],
            cs=cs,
            gold_earned=participant["goldEarned"],
            total_damage_dealt=participant["totalDamageDealtToChampions"],
            vision_score=participant["visionScore"],
            win=participant["win"],
            game_mode=info["gameMode"],
            queue_type=queue_type,
            game_duration_seconds=info["gameDuration"],
            timestamp_ms=info["gameCreation"],
            role=my_role,
            lane_opponents=lane_opponents,
            ally_team=ally_team,
            enemy_team=enemy_team,
            kill_participation=kill_participation,
            damage_physical=damage_physical,
            damage_magical=damage_magical,
            damage_true=damage_true,
            game_version=game_version,
            runes=parse_runes(participant.get("perks"), rune_data),
            objective_stats=parse_objective_stats(participant),
            scuttle_stats=parse_scuttle_stats(match_data, puuid),
        )

    def parse_timeline(
        self,
        timeline_data: dict,
        match_id: str,
        puuid: str,  # noqa: ARG002 - reserved for future cross-reference validation
        participant_id: int,
        item_data: dict[int, dict[str, str]] | None = None,
        opponent_ids: list[int] | None = None,
        tracked_opponents: list[dict] | None = None,
        team_id: int | None = None,
    ) -> PlayerStats:
        """Extract PlayerStats from match timeline JSON.

        tracked_opponents: entries from resolve_tracked_opponents whose
            per-minute position and CS are kept in opponent_timelines.
        team_id: my teamId; derived from participant_id (1-5 → 100) when omitted.
        """
        frames = timeline_data["info"]["frames"]
        if team_id is None:
            team_id = 100 if participant_id <= 5 else 200

        cs_timeline: list[dict] = []
        champion_kill_events: list[dict] = []
        elite_monster_kills: list[dict] = []
        turret_plate_events: list[dict] = []
        opponent_timelines: list[dict] = [
            {**o, "frames": []} for o in (tracked_opponents or [])
        ]

        gold_timeline: list[int] = []
        position_timeline: list[dict] = []
        jungle_cs_timeline: list[dict] = []
        kill_timestamps: list[int] = []
        death_timestamps: list[int] = []
        assist_timestamps: list[int] = []
        objective_events: list[dict] = []
        item_purchases: list[dict] = []
        skill_level_ups: list[dict] = []
        level_ups: list[dict] = []
        opponent_level_ups: list[dict] = []
        opponent_ids = opponent_ids or []

        pid_str = str(participant_id)
        item_data = item_data or {}

        for frame in frames:
            # Gold timeline: gold at each minute frame
            participant_frames = frame.get("participantFrames", {})
            if pid_str in participant_frames:
                participant_frame = participant_frames[pid_str]
                frame_ts_seconds = frame.get("timestamp", 0) // 1000
                gold_timeline.append(participant_frame["totalGold"])

                position = participant_frame.get("position")
                if isinstance(position, dict):
                    x = position.get("x")
                    y = position.get("y")
                    if isinstance(x, int) and isinstance(y, int):
                        position_timeline.append({
                            "timestamp": frame_ts_seconds,
                            "x": x,
                            "y": y,
                        })

                jungle_cs = participant_frame.get("jungleMinionsKilled")
                if isinstance(jungle_cs, int):
                    jungle_cs_timeline.append({
                        "timestamp": frame_ts_seconds,
                        "jungle_cs": jungle_cs,
                    })

                total_cs = _total_cs(participant_frame)
                if total_cs is not None:
                    cs_timeline.append({
                        "timestamp": frame_ts_seconds,
                        "cs": total_cs,
                    })

            for opponent in opponent_timelines:
                opp_frame = participant_frames.get(str(opponent["participant_id"]))
                if not isinstance(opp_frame, dict):
                    continue
                ox, oy = _xy(opp_frame.get("position"))
                opp_jungle = opp_frame.get("jungleMinionsKilled")
                opponent["frames"].append({
                    "timestamp": frame.get("timestamp", 0) // 1000,
                    "x": ox,
                    "y": oy,
                    "cs": _total_cs(opp_frame),
                    "jungle_cs": opp_jungle if isinstance(opp_jungle, int) else None,
                })

            # Events
            for event in frame.get("events", []):
                event_type = event.get("type")
                ts_seconds = event.get("timestamp", 0) // 1000

                if event_type == "CHAMPION_KILL":
                    killer_id = event.get("killerId")
                    victim_id = event.get("victimId")
                    assisting = event.get("assistingParticipantIds") or []

                    if killer_id == participant_id:
                        kill_timestamps.append(ts_seconds)
                    if victim_id == participant_id:
                        death_timestamps.append(ts_seconds)
                    if participant_id in assisting:
                        assist_timestamps.append(ts_seconds)

                    if killer_id == participant_id:
                        involvement = "killer"
                    elif victim_id == participant_id:
                        involvement = "victim"
                    elif participant_id in assisting:
                        involvement = "assist"
                    else:
                        involvement = None
                    if involvement:
                        kx, ky = _xy(event.get("position"))
                        champion_kill_events.append({
                            "timestamp": ts_seconds,
                            "involvement": involvement,
                            "x": kx,
                            "y": ky,
                            "killer_id": killer_id,
                            "victim_id": victim_id,
                            "assisting_participant_ids": list(assisting),
                        })

                elif event_type in ("ELITE_MONSTER_KILL", "BUILDING_KILL"):
                    objective_events.append({
                        "type": event_type,
                        "timestamp": ts_seconds,
                        **{k: v for k, v in event.items() if k not in ("type", "timestamp")},
                    })
                    if event_type == "ELITE_MONSTER_KILL":
                        mx, my = _xy(event.get("position"))
                        elite_killer_id = event.get("killerId")
                        killer_team_id = event.get("killerTeamId")
                        if killer_team_id is None and isinstance(elite_killer_id, int) and 1 <= elite_killer_id <= 10:
                            killer_team_id = 100 if elite_killer_id <= 5 else 200
                        elite_monster_kills.append({
                            "timestamp": ts_seconds,
                            "monster_type": event.get("monsterType"),
                            "monster_sub_type": event.get("monsterSubType"),
                            "killer_team_id": killer_team_id,
                            "killer_id": elite_killer_id,
                            # killerTeamId 300 (killerId 0) is the neutral team: the monster
                            # despawned (herald at 19:45, grubs at 14:45) and nobody took it.
                            "by_my_team": (
                                killer_team_id == team_id if killer_team_id in (100, 200) else None
                            ),
                            "killed_by_me": elite_killer_id == participant_id,
                            "assisted_by_me": participant_id
                            in (event.get("assistingParticipantIds") or []),
                            "x": mx,
                            "y": my,
                        })

                elif event_type == "TURRET_PLATE_DESTROYED":
                    turret_plate_events.append(_parse_plate_event(event, participant_id, team_id))

                elif event_type == "LEVEL_UP":
                    evt_pid = event.get("participantId")
                    level = event.get("level", 0)
                    if evt_pid == participant_id:
                        level_ups.append({
                            "timestamp": ts_seconds,
                            "level": level,
                        })
                    elif evt_pid in opponent_ids:
                        opponent_level_ups.append({
                            "timestamp": ts_seconds,
                            "level": level,
                            "participant_id": evt_pid,
                        })

                elif event_type == "SKILL_LEVEL_UP":
                    if event.get("participantId") == participant_id:
                        slot = event.get("skillSlot", 0)
                        level_up_type = event.get("levelUpType", "NORMAL")
                        # skillSlot: 1=Q, 2=W, 3=E, 4=R
                        slot_name = {1: "Q", 2: "W", 3: "E", 4: "R"}.get(slot, f"?{slot}")
                        skill_level_ups.append({
                            "timestamp": ts_seconds,
                            "skill": slot_name,
                            "type": level_up_type,
                        })

                elif event_type == "ITEM_PURCHASED":
                    if event.get("participantId") == participant_id:
                        item_id = event.get("itemId", 0)
                        info = item_data.get(item_id, {})
                        item_purchases.append({
                            "item_id": item_id,
                            "timestamp": ts_seconds,
                            "item_name": info.get("name", f"Item {item_id}"),
                            "item_type": info.get("type", "component"),
                        })

        # Number completed items as "コア（N個目）"
        core_count = 0
        type_labels = {
            "ward": "ワード（視界）",
            "consumable": "消費",
            "component": "素材",
            "boots": "ブーツ",
        }
        for item in item_purchases:
            raw_type = item["item_type"]
            if raw_type == "completed":
                core_count += 1
                item["item_type_label"] = f"コア（{core_count}個目）"
            else:
                item["item_type_label"] = type_labels.get(raw_type, raw_type)

        # Compute per-frame team gold difference (my team - enemy team).
        # Riot participant IDs 1-5 are team 1, 6-10 are team 2.
        my_team_ids = (
            {str(i) for i in range(1, 6)}
            if participant_id <= 5
            else {str(i) for i in range(6, 11)}
        )
        enemy_team_ids = (
            {str(i) for i in range(6, 11)}
            if participant_id <= 5
            else {str(i) for i in range(1, 6)}
        )
        gold_diff_timeline: list[int] = []
        for frame in frames:
            pframes = frame.get("participantFrames", {})
            my_gold = sum(pframes[pid]["totalGold"] for pid in my_team_ids if pid in pframes)
            enemy_gold = sum(pframes[pid]["totalGold"] for pid in enemy_team_ids if pid in pframes)
            gold_diff_timeline.append(my_gold - enemy_gold)

        return PlayerStats(
            match_id=match_id,
            gold_timeline=gold_timeline,
            gold_diff_timeline=gold_diff_timeline,
            position_timeline=position_timeline,
            jungle_cs_timeline=jungle_cs_timeline,
            kill_timestamps=kill_timestamps,
            death_timestamps=death_timestamps,
            assist_timestamps=assist_timestamps,
            objective_events=objective_events,
            item_purchases=item_purchases,
            skill_level_ups=skill_level_ups,
            level_ups=level_ups,
            opponent_level_ups=opponent_level_ups,
            cs_timeline=cs_timeline,
            opponent_timelines=opponent_timelines,
            champion_kill_events=champion_kill_events,
            elite_monster_kills=elite_monster_kills,
            participant_id=participant_id,
            team_id=team_id,
            turret_plate_events=turret_plate_events,
        )
