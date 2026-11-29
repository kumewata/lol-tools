// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import { embedUrl, lossSecond, rowSeconds, videoClock, videoId, videoSecond } from "../src/refvideo.ts";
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
