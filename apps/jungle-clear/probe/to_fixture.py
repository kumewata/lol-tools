"""Shrinks a probe log (JSON lines) into a test fixture for the Rust tracker.

Keeps only what `tracker::Sample` reads, one poll per line:

    gameTime,currentGold,level,creepScore[,currentHealth,maxHealth]

The two health columns are written when the log has them (probes from the
health-logging version on); the tracker reads a 4-column line as no health.
A failed poll becomes a line with a single `-`. Everything else (wall clock,
champion, events, latency) is dropped, so no player names reach the fixture.

    python apps/jungle-clear/probe/to_fixture.py probe-run1.jsonl \
        apps/jungle-clear/src-tauri/fixtures/probe-run1.csv
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path


def convert(lines: list[str]) -> list[str]:
    out = []
    for line in lines:
        row = json.loads(line)
        if "error" in row or row.get("gameTime") is None:
            out.append("-")
            continue
        fields = (
            f"{row['gameTime']:.2f},{row['currentGold']:.2f},"
            f"{int(row['level'])},{int(row['creepScore'])}"
        )
        if row.get("currentHealth") is not None and row.get("maxHealth") is not None:
            fields += f",{row['currentHealth']:.2f},{row['maxHealth']:.2f}"
        out.append(fields)
    return out


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("src", type=Path)
    parser.add_argument("dst", type=Path)
    args = parser.parse_args()
    rows = convert(args.src.read_text(encoding="utf-8").splitlines())
    args.dst.parent.mkdir(parents=True, exist_ok=True)
    args.dst.write_text("\n".join(rows) + "\n", encoding="utf-8", newline="\n")
    print(f"{len(rows)} rows -> {args.dst}")


if __name__ == "__main__":
    main()
