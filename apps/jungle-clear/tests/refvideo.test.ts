// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import {
  anchorLabel,
  anchorTime,
  embedUrl,
  lossSecond,
  parseClock,
  rowSeconds,
  videoClock,
  videoId,
  videoOffset,
  videoSecond,
} from "../src/refvideo.ts";
import { type SplitRow, splitTable } from "../src/splits.ts";

const row: SplitRow = {
  camp: "gromp",
  kill: 100,
  segment: 22,
  hit: 85,
  start_source: "mark",
  travel: 7,
  fight: 15,
  leave: null,
  overlap: null,
  actual_travel: null,
  ref_kill: 96,
  ref_hit: 82,
  ref_start_source: "manual",
  ref_segment: 18,
  ref_travel: 4,
  ref_fight: 14,
  segment_delta: 4,
  total_delta: 4,
  hit_delta: 3,
  travel_delta: 3,
  fight_delta: 1,
};

test("an in-game time is at itself plus the offset in the video, never before 0", () => {
  assert.equal(videoSecond(96, 195), 291);
  assert.equal(videoSecond(96, 195, 5), 286);
  assert.equal(videoSecond(55, -60, 1), 0);
});

test("the video anchor shows the first fight start, or the first camp's spawn without one", () => {
  assert.equal(anchorTime(58.5, "red"), 58.5);
  assert.equal(anchorTime(null, "red"), 55);
  assert.equal(anchorTime(undefined, "gromp"), 67);
  assert.equal(anchorTime(null, undefined), 55);
});

test("the typed anchor's moment is where the first fight start opens, whatever it is later edited to", () => {
  // The video shows the first hit at 4:13.5, in-game 0:58.5: 0:00 is at 3:15.
  assert.equal(videoOffset(253.5, anchorTime(58.5, "red")), 195);
  for (const start of [58.5, 60, 61.2]) {
    const offset = videoOffset(253.5, anchorTime(start, "red"));
    assert.equal(videoSecond(start, offset), 253.5);
  }
  // Without a fight start the anchor is the spawn: 4:10 at 0:55.
  assert.equal(videoOffset(250, anchorTime(null, "red")), 195);
});

test("the anchor field names the moment to stop the video at", () => {
  assert.equal(anchorLabel(58.5, "red", "レッド"), "最初のキャンプ（レッド）を殴り始めた場面（ゲーム内 0:58.5）が動画の");
  assert.equal(
    anchorLabel(null, "gromp", "グロンプ"),
    "お手本に殴り始めがないので、最初のキャンプ（グロンプ）が出現した場面（ゲーム内 1:07.0）が動画の",
  );
  // A form with nothing typed yet does not say the reference lacks anything.
  assert.equal(
    anchorLabel(null, "blue", "青バフ", false),
    "最初のキャンプ（青バフ）が出現した場面（ゲーム内 0:55.0）が動画の",
  );
});

test("a typed fight start reads the way the Rust side parses it", () => {
  assert.equal(parseClock(" 0:58.5 "), 58.5);
  assert.equal(parseClock("58.5"), 58.5);
  assert.equal(parseClock("1:02"), 62);
  for (const text of ["", "任意", "1:75", "-3", "1:2:3"]) assert.equal(parseClock(text), null, text);
});

test("the reference's kill and fight start link a little before the moment", () => {
  assert.deepEqual(rowSeconds(row, 195), { kill: 96 + 195 - 5, start: 82 + 195 - 1 });
  assert.deepEqual(rowSeconds({ ...row, ref_hit: null }, 195), { kill: 286, start: null });
});

test("the worst segment links to the walk from before the previous kill, or to the fight", () => {
  const loss = { index: 0, part: "travel" as const, seconds: 3, segment_delta: 4 };
  // The segment starts at the previous kill: 96 - 18 = 78.
  assert.equal(lossSecond(loss, row, 100), 78 + 100 - 2);
  assert.equal(lossSecond({ ...loss, part: "segment" }, row, 100), 176);
  assert.equal(lossSecond({ ...loss, part: "fight" }, row, 100), 82 + 100 - 1);
  assert.equal(lossSecond({ ...loss, part: "fight" }, { ...row, ref_hit: null }, 100), null);
  assert.equal(lossSecond(loss, { ...row, ref_kill: null, ref_segment: null }, 100), null);
});

test("only a stored watch URL with a valid id gives a video id", () => {
  assert.equal(videoId("https://www.youtube.com/watch?v=dQw4w9WgXcQ"), "dQw4w9WgXcQ");
  assert.equal(videoId("https://www.youtube.com/watch?v=bad"), null);
  assert.equal(videoId("not a url"), null);
  assert.equal(videoId(null), null);
});

test("the embedded player starts at a whole second on youtube-nocookie.com", () => {
  const url = new URL(embedUrl("dQw4w9WgXcQ", 290.7));
  assert.equal(url.origin, "https://www.youtube-nocookie.com");
  assert.equal(url.pathname, "/embed/dQw4w9WgXcQ");
  assert.equal(url.searchParams.get("start"), "290");
  assert.equal(url.searchParams.get("enablejsapi"), "1");
});

test("video times read back the way the offset field parses them", () => {
  assert.equal(videoClock(195), "3:15.0");
  assert.equal(videoClock(3723.5), "1:02:03.5");
  assert.equal(videoClock(-5), "-0:05.0");
  assert.equal(videoClock(-0.01), "0:00.0");
});

test("with the reference's video, its times in the table open it there", () => {
  const html = splitTable([row], {
    refVideo: { offset: 195 },
    loss: { index: 0, part: "fight", seconds: 1, segment_delta: 4 },
  });
  assert.match(html, /data-ref-video="286"[^>]*>1:36\.0</);
  assert.match(html, /data-ref-video="276"[^>]*>1:22\.0</);
  assert.match(html, /data-ref-video="276">お手本の動画で見る</);
  assert.doesNotMatch(splitTable([row]), /data-ref-video/);
});
