// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import {
  type Draft,
  type Edit,
  type Press,
  apply,
  clearTimes,
  gameAt,
  onInfo,
  parseVideoClock,
  playbackAt,
  press,
  stepRate,
} from "../src/capture.ts";
import { videoId } from "../src/refvideo.ts";

const empty = (n = 6): Draft => ({ kills: Array(n).fill(""), starts: Array(n).fill(""), anchor: "" });

/** Presses `keys` in order at their video seconds, as the form would end up. */
function run(d: Draft, keys: [Press, number][], firstCamp: "blue" | "gromp" = "blue"): Draft {
  for (const [key, video] of keys) {
    const edits = press(d, key, video, firstCamp);
    if (typeof edits === "string") throw new Error(edits);
    d = apply(d, edits).draft;
  }
  return d;
}

test("S makes the video second the first camp's fight start at its spawn", () => {
  const d = run(empty(), [["sync", 253.5]]);
  assert.equal(d.anchor, "4:13.5");
  assert.equal(d.starts[0], "0:55.0");
  assert.equal(gameAt(d, 253.5, "blue"), 55);
  assert.equal(gameAt(d, 300, "blue"), 101.5);
  // Gromp spawns at 1:07.
  assert.equal(run(empty(), [["sync", 100]], "gromp").starts[0], "1:07.0");
});

test("S keeps a typed first fight start and anchors the video to it", () => {
  const d = run({ ...empty(), starts: ["0:56.0", "", "", "", "", ""] }, [["sync", 200]]);
  assert.equal(d.starts[0], "0:56.0");
  assert.equal(gameAt(d, 210, "blue"), 66);
});

test("K and A fill the route's camps in order, converting video seconds to game time", () => {
  const d = run(empty(), [
    ["sync", 253.5], // blue fight start = 0:55
    ["kill", 270.0], // blue dies at 1:11.5
    ["start", 275.0], // gromp hit at 1:16.5
    ["kill", 283.3], // gromp dies at 1:24.8
    ["kill", 295.0], // wolves (no fight start)
  ]);
  assert.deepEqual(d.kills, ["1:11.5", "1:24.8", "1:36.5", "", "", ""]);
  assert.deepEqual(d.starts, ["0:55.0", "1:16.5", "", "", "", ""]);
});

test("A before the previous camp dies goes to the next camp, and so does the next A after it", () => {
  const d = run(empty(), [
    ["sync", 0],
    ["start", 10], // gromp started while blue still lives
    ["kill", 12], // blue
    ["start", 25], // wolves: gromp already has its start
  ]);
  assert.deepEqual(d.starts.slice(0, 3), ["0:55.0", "1:05.0", "1:20.0"]);
  assert.deepEqual(d.kills.slice(0, 2), ["1:07.0", ""]);
});

test("a typed or cleared field changes where the next press goes", () => {
  const d = run({ ...empty(3), kills: ["1:10.0", "", "1:40.0"] }, [["sync", 0], ["kill", 30]]);
  assert.deepEqual(d.kills, ["1:10.0", "1:25.0", "1:40.0"]);
});

test("presses that cannot write say why", () => {
  assert.match(press(empty(), "kill", 10, "blue") as string, /先に S/);
  const anchored = run(empty(1), [["sync", 100]]);
  assert.match(press(anchored, "kill", 0, "blue") as string, /0:00 より前/);
  const full = run(anchored, [["kill", 120]]);
  assert.match(press(full, "kill", 130, "blue") as string, /全キャンプの撃破/);
  assert.match(press(full, "start", 130, "blue") as string, /殴り始めを入れられる/);
});

test("undo restores exactly what each press changed, after a typed fix in between", () => {
  let d = empty(2);
  const undo: Edit[][] = [];
  const step = (edits: Edit[] | string) => {
    assert.notEqual(typeof edits, "string");
    const r = apply(d, edits as Edit[]);
    undo.push(r.undo);
    d = r.draft;
  };
  step(press(d, "sync", 100, "blue"));
  step(press(d, "kill", 120, "blue"));
  d = { ...d, kills: ["1:15.5", ""] }; // typed fix
  step(press(d, "kill", 130, "blue"));
  d = apply(d, undo.pop()!).draft;
  assert.deepEqual(d.kills, ["1:15.5", ""]);
  d = apply(d, undo.pop()!).draft;
  assert.deepEqual(d.kills, ["", ""]);
  d = apply(d, undo.pop()!).draft;
  assert.deepEqual(d, empty(2));
});

test("clearing the times empties the anchor too and undoes as one step", () => {
  const before = run(empty(2), [["sync", 100], ["kill", 120], ["start", 125]]);
  assert.equal(before.anchor, "1:40.0");
  const r = apply(before, clearTimes(before));
  assert.deepEqual(r.draft, empty(2));
  assert.deepEqual(apply(r.draft, r.undo).draft, before);
});

test("video times parse like parse_video_time", () => {
  assert.equal(parseVideoClock("4:13.5"), 253.5);
  assert.equal(parseVideoClock("1:02:03.5"), 3723.5);
  assert.equal(parseVideoClock("95.5"), 95.5);
  assert.equal(parseVideoClock("-0:05"), -5);
  assert.equal(parseVideoClock("1:60:00"), null);
  assert.equal(parseVideoClock(""), null);
  assert.equal(parseVideoClock("abc"), null);
});

test("the playback second runs on between the player's reports at its rate", () => {
  let p = { time: 0, at: 0, rate: 1, playing: false };
  p = onInfo(p, { currentTime: 10, playerState: 1, playbackRate: 0.5 }, 1000);
  assert.equal(playbackAt(p, 1000), 10);
  assert.equal(playbackAt(p, 3000), 11);
  // A report with only the state (paused) freezes where it had got to.
  p = onInfo(p, { playerState: 2 }, 3000);
  assert.equal(playbackAt(p, 9000), 11);
  // Buffering stops the clock too.
  p = onInfo(p, { playerState: 1, currentTime: 11 }, 9000);
  p = onInfo(p, { playerState: 3 }, 10000);
  assert.equal(playbackAt(p, 20000), 11.5);
});

test("< and > step through the playback rates and stop at the ends", () => {
  assert.equal(stepRate(1, -1), 0.75);
  assert.equal(stepRate(0.5, -1), 0.25);
  assert.equal(stepRate(0.25, -1), 0.25);
  assert.equal(stepRate(1, 1), 1);
  assert.equal(stepRate(1.5, -1), 0.75);
});

test("typed YouTube URLs give their video id like youtube_video_id", () => {
  const id = "dQw4w9WgXcQ";
  for (const url of [
    `https://www.youtube.com/watch?v=${id}`,
    `https://www.youtube.com/watch?t=10&v=${id}`,
    `youtube.com/watch?v=${id}`,
    `https://youtu.be/${id}?t=42`,
    `https://m.youtube.com/shorts/${id}`,
    `https://www.youtube.com/live/${id}/`,
    `https://www.youtube-nocookie.com/embed/${id}`,
  ]) {
    assert.equal(videoId(url), id, url);
  }
  for (const url of [
    `https://example.com/watch?v=${id}`,
    `https://youtu.be/short`,
    `ftp://youtu.be/${id}`,
    `https://youtube.com:8080/watch?v=${id}`,
    "",
    null,
  ]) {
    assert.equal(videoId(url), null, String(url));
  }
});
