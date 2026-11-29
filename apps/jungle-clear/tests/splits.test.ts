// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import { type SplitRow, breakdownLine, delta, splitTable } from "../src/splits.ts";

const empty: SplitRow = {
  camp: "blue",
  kill: null,
  segment: null,
  hit: null,
  start_source: null,
  travel: null,
  fight: null,
  leave: null,
  overlap: null,
  actual_travel: null,
  ref_kill: null,
  ref_hit: null,
  ref_start_source: null,
  ref_segment: null,
  ref_travel: null,
  ref_fight: null,
  segment_delta: null,
  total_delta: null,
  hit_delta: null,
  travel_delta: null,
  fight_delta: null,
};

/** A killed camp compared against a reference with a fight start on both sides. */
const killed = (over: Partial<SplitRow> = {}): SplitRow => ({
  ...empty,
  kill: 80,
  segment: 25,
  hit: 57,
  start_source: "hit",
  travel: 2,
  fight: 23,
  ref_kill: 78,
  ref_hit: 56,
  ref_start_source: "hit",
  ref_segment: 23,
  ref_travel: 1,
  ref_fight: 22,
  segment_delta: 2,
  total_delta: 2,
  hit_delta: 1,
  travel_delta: 1,
  fight_delta: 1,
  ...over,
});

/** The body rows of a rendered table. */
const bodyRows = (html: string) => html.split("<tbody>")[1].split("<tr").slice(1);
const gapTitles = (html: string) => [...html.matchAll(/class="gap" title="([^"]*)"/g)].map((m) => m[1]);

test("only deltas beyond the 0.5 s noise are colored", () => {
  assert.match(delta(0.5), /class="even"/);
  assert.match(delta(-0.5), /class="even"/);
  assert.match(delta(0.3), /class="even"/);
  assert.match(delta(0.6), /class="slower"/);
  assert.match(delta(-0.6), /class="faster"/);
});

test("a camp not reached yet shows no missing-data marks", () => {
  const unreached = { ...empty, camp: "gromp" as const, ref_kill: 95, ref_hit: 82, ref_segment: 17 };
  const [, row] = bodyRows(splitTable([killed(), unreached]));
  assert.deepEqual(gapTitles(row), []);
  assert.doesNotMatch(splitTable([killed(), unreached]), /データなし/);
});

test("a reference without any fight start is said once, not in every cell", () => {
  const noRef = { ref_hit: null, ref_start_source: null, ref_travel: null, ref_fight: null, hit_delta: null, travel_delta: null, fight_delta: null };
  const html = splitTable([killed(noRef), killed({ ...noRef, camp: "gromp" })]);
  assert.equal(html.match(/お手本に殴り始めがないので/g)?.length, 1);
  assert.ok(gapTitles(html).every((t) => !t.includes("お手本にこのキャンプの殴り始めがない")));
});

test("each missing value says which side lacks what", () => {
  const html = splitTable([
    killed({ leave: null, overlap: null }),
    killed({ camp: "gromp", ref_hit: null, ref_travel: null, ref_fight: null, hit_delta: null, travel_delta: null, fight_delta: null }),
    killed({ camp: "wolves", hit: null, start_source: null, travel: null, fight: null, hit_delta: null, travel_delta: null, fight_delta: null }),
  ]);
  const [first, second, third] = bodyRows(html).map(gapTitles);
  assert.ok(first.some((t) => t.includes("離脱開始の印がない。録画で D")));
  assert.ok(first.some((t) => t.includes("1 つ目のキャンプには前のキャンプがない")));
  assert.ok(second.some((t) => t.includes("お手本にこのキャンプの殴り始めがない")));
  assert.ok(second.every((t) => !t.includes("自分の殴り始めがない")));
  assert.ok(third.some((t) => t.includes("自分の殴り始めがない")));
  assert.ok(third.every((t) => !t.includes("お手本にこのキャンプの殴り始めがない")));
});

test("an unsplit worst segment points at the side that lacks the fight start", () => {
  const rows = [killed({ ref_hit: null, ref_travel: null, ref_fight: null, hit_delta: null, travel_delta: null, fight_delta: null })];
  const html = splitTable(rows, { loss: { index: 0, part: "segment", seconds: 2, segment_delta: 2 } });
  assert.match(html, /お手本の編集で殴り始めを入れると分けられる/);
  assert.doesNotMatch(html, /印 A を打つと分けられる/);
  const own = [killed({ hit: null, start_source: null, travel: null, fight: null, hit_delta: null, travel_delta: null, fight_delta: null })];
  const ownHtml = splitTable(own, { loss: { index: 0, part: "segment", seconds: 2, segment_delta: 2 } });
  assert.match(ownHtml, /印 A を打つと分けられる/);
  assert.doesNotMatch(ownHtml, /お手本の編集で殴り始めを入れると/);
});

test("the overall delta is split into travel and fight before the worst segment", () => {
  const rows = [killed({ total_delta: 1 }), killed({ camp: "gromp", total_delta: 7.1 })];
  const line = breakdownLine(rows, { total: 7.1, travel: -0.4, fight: 7.5, unsplit: 0 });
  assert.equal(line.replace(/<[^>]+>/g, ""), "総合差 +7.1 = 移動 -0.4 / 戦闘 +7.5");
  const html = splitTable(rows, {
    breakdown: { total: 7.1, travel: -0.4, fight: 7.5, unsplit: 0 },
    loss: { index: 1, part: "travel", seconds: 1.1, segment_delta: 2.2 },
  });
  assert.ok(html.indexOf("総合差") < html.indexOf("一番損した区間"));
  const partial = breakdownLine(rows, { total: 7.1, travel: -0.4, fight: 6.5, unsplit: 1 });
  assert.match(partial.replace(/<[^>]+>/g, ""), /分けられない区間 \+1\.0$/);
  const midway = [killed({ total_delta: 1 }), { ...empty, camp: "gromp" as const, ref_kill: 95 }];
  assert.match(breakdownLine(midway, { total: 1, travel: 0.5, fight: 0.5, unsplit: 0 }), /^<p class="breakdown">青バフまで/);
});

test("the reference's fight start shows where it came from, and differing sources are flagged", () => {
  const html = splitTable([killed({ start_source: "hit", ref_start_source: "manual" })]);
  const [row] = bodyRows(html);
  assert.match(row, /手入力/);
  assert.match(row, /title="自分とお手本で殴り始めの由来が違う/);
  const same = bodyRows(splitTable([killed({ start_source: "mark", ref_start_source: "manual" })]))[0];
  assert.doesNotMatch(same, /由来が違う/);
});
