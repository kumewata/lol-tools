"""Live Client Data API probe for the jungle full-clear practice app (step 1).

Polls https://127.0.0.1:2999/liveclientdata/allgamedata and writes one JSON line
per poll. The console shows only changes: gold, creep score, level, attack speed,
health drops and heals, new events, and gameTime going backwards (a practice
tool reset). The first health drop after a quiet stretch is marked HIT as a
candidate for when a camp started hitting back.

Standard library only, so it runs with any Python 3.10+:

    python apps/jungle-clear/probe/live_client_probe.py --out probe.jsonl
"""

from __future__ import annotations

import argparse
import json
import ssl
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

DEFAULT_URL = "https://127.0.0.1:2999/liveclientdata/allgamedata"
# A health drop this long (game seconds) after the previous one starts a new hit.
HIT_QUIET_SECONDS = 3.0
# Health gains below this are passive regeneration and stay off the console.
HEAL_MIN = 10.0


def fetch(url: str, ctx: ssl.SSLContext, timeout: float) -> dict:
    with urllib.request.urlopen(url, context=ctx, timeout=timeout) as resp:
        return json.load(resp)


def snapshot(data: dict) -> dict:
    """Pick the fields the split timer may use from one allgamedata response."""
    active = data.get("activePlayer") or {}
    riot_id = active.get("riotId") or active.get("summonerName")
    me = next(
        (
            p
            for p in data.get("allPlayers") or []
            if riot_id in (p.get("riotId"), p.get("summonerName"))
        ),
        {},
    )
    scores = me.get("scores") or {}
    stats = active.get("championStats") or {}
    events = (data.get("events") or {}).get("Events") or []
    return {
        "gameTime": (data.get("gameData") or {}).get("gameTime"),
        "gameMode": (data.get("gameData") or {}).get("gameMode"),
        "currentGold": active.get("currentGold"),
        "level": active.get("level"),
        "creepScore": scores.get("creepScore"),
        "currentHealth": stats.get("currentHealth"),
        "maxHealth": stats.get("maxHealth"),
        "attackSpeed": stats.get("attackSpeed"),
        "championName": me.get("championName"),
        "eventCount": len(events),
        "lastEvents": events[-3:],
    }


def describe_health(prev: dict, cur: dict, last_drop: float | None) -> str | None:
    """Notes a health drop (HIT when it follows a quiet stretch) or a heal."""
    a, b, t = prev["currentHealth"], cur["currentHealth"], cur["gameTime"]
    if a is None or b is None or a == b:
        return None
    hp = f"HP {a:.0f} -> {b:.0f} ({b - a:+.0f}) of {cur['maxHealth'] or 0:.0f}"
    if b > a:
        return f"heal {hp}" if b - a >= HEAL_MIN else None
    if last_drop is None or t is None or not 0 <= t - last_drop < HIT_QUIET_SECONDS:
        return f"HIT {hp}"
    return f"    {hp}"


def describe_change(prev: dict | None, cur: dict, last_drop: float | None = None) -> list[str]:
    if prev is None:
        return [f"first sample mode={cur['gameMode']} champion={cur['championName']}"]
    notes = []
    if prev["gameTime"] is not None and cur["gameTime"] is not None:
        if cur["gameTime"] < prev["gameTime"]:
            notes.append(f"RESET gameTime {prev['gameTime']:.2f} -> {cur['gameTime']:.2f}")
    for key in ("currentGold", "creepScore", "level", "attackSpeed"):
        a, b = prev[key], cur[key]
        if a is not None and b is not None and a != b:
            notes.append(f"{key} {a:g} -> {b:g} ({b - a:+g})")
    if cur["eventCount"] > prev["eventCount"]:
        new = cur["eventCount"] - prev["eventCount"]
        names = [e.get("EventName") for e in cur["lastEvents"][-new:]]
        notes.append(f"events +{new} {names}")
    health = describe_health(prev, cur, last_drop)
    if health:
        notes.append(health)
    return notes


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--url", default=DEFAULT_URL)
    parser.add_argument("--interval", type=float, default=0.25, help="seconds between polls")
    parser.add_argument("--out", type=Path, default=Path("live_client_probe.jsonl"))
    parser.add_argument("--raw", action="store_true", help="also store the full response in each line")
    parser.add_argument("--timeout", type=float, default=1.0)
    args = parser.parse_args()

    # The game serves a self-signed certificate on localhost only.
    ctx = ssl.create_default_context()
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE

    prev: dict | None = None
    polls = errors = 0
    game_time_changes: list[float] = []
    last_change_wall: float | None = None
    last_drop: float | None = None
    print(f"polling {args.url} every {args.interval}s, writing {args.out} (Ctrl+C to stop)")
    with args.out.open("a", encoding="utf-8") as out:
        try:
            while True:
                started = time.time()
                polls += 1
                line: dict = {"wall": started}
                try:
                    data = fetch(args.url, ctx, args.timeout)
                except (urllib.error.URLError, TimeoutError, ConnectionError, json.JSONDecodeError) as exc:
                    errors += 1
                    line["error"] = repr(exc)
                    if prev is not None or errors == 1:
                        print(f"[{time.strftime('%H:%M:%S')}] no data: {exc}")
                    prev = None
                else:
                    cur = snapshot(data)
                    line.update(cur)
                    line["latencyMs"] = round((time.time() - started) * 1000, 1)
                    if args.raw:
                        line["raw"] = data
                    if prev is not None and cur["gameTime"] != prev["gameTime"]:
                        if last_change_wall is not None:
                            game_time_changes.append(started - last_change_wall)
                        last_change_wall = started
                    for note in describe_change(prev, cur, last_drop):
                        print(f"[{time.strftime('%H:%M:%S')}] t={cur['gameTime']:.2f} {note}")
                    if prev is not None and None not in (prev["currentHealth"], cur["currentHealth"]):
                        if cur["currentHealth"] < prev["currentHealth"]:
                            last_drop = cur["gameTime"]
                    prev = cur
                out.write(json.dumps(line, ensure_ascii=False) + "\n")
                out.flush()
                time.sleep(max(0.0, args.interval - (time.time() - started)))
        except KeyboardInterrupt:
            pass

    print(f"\npolls={polls} errors={errors}")
    if game_time_changes:
        avg = sum(game_time_changes) / len(game_time_changes)
        print(f"gameTime changed {len(game_time_changes)} times, mean wall gap {avg * 1000:.0f} ms")
    return 0


if __name__ == "__main__":
    sys.exit(main())
