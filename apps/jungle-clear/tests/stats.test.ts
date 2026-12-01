// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import {
  type CampStats,
  type Stats,
  type StatsFilter,
  championOptions,
  championValue,
  parseChampion,
  parsePeriod,
  countLine,
  periodValue,
  spread,
  statsBody,
} from "../src/stats.ts";

const filter: StatsFilter = { champion: "all", period: "all", include_aborted: false };

const camp = (over: Partial<CampStats> = {}): CampStats => ({
  camp: "blue",
  kill: { count: 3, best: 78, mean: 79, sd: 1 },
  segment: { count: 3, best: 23, mean: 24, sd: 1 },
  travel: null,
  fight: null,
  ref_kill: null,
  ref_segment: null,
  kill_mean_delta: null,
  kill_best_delta: null,
  segment_mean_delta: null,
  ...over,
});

const stats = (over: Partial<Stats> = {}): Stats => ({
  trials: 3,
  aborted: 0,
  early_kills: 0,
  excluded: 0,
  rows: [camp(), camp({ camp: "gromp", segment: { count: 3, best: 18, mean: 21, sd: 2.5 } })],
  most_variable: 1,
  champions: ["Talon"],
  has_unknown_champion: false,
  ...over,
});

test("filters round-trip through their select values", () => {
  for (const p of ["all", "today", { last: 10 }] as const) assert.deepEqual(parsePeriod(periodValue(p)), p);
  for (const c of ["all", "unknown", { is: "Talon" }] as const) assert.deepEqual(parseChampion(championValue(c)), c);
  assert.equal(parsePeriod("bogus"), "all");
});

test("champion choices add unknown only when some trial has none, and keep the chosen one", () => {
  assert.deepEqual(championOptions(stats(), "all").map(([v]) => v), ["all", "is:Talon"]);
  assert.deepEqual(
    championOptions(stats({ has_unknown_champion: true }), { is: "Kayn" }).map(([v]) => v),
    ["all", "is:Talon", "is:Kayn", "unknown"],
  );
});

test("one value has no spread", () => {
  // In a table cell the unit is in the head; in a sentence it follows a space.
  assert.equal(spread({ count: 2, best: 1, mean: 2, sd: 1.44 }), "±1.4");
  assert.equal(spread({ count: 2, best: 1, mean: 2, sd: 1.44 }, true), "±1.4 秒");
  assert.match(spread({ count: 1, best: 1, mean: 1, sd: null }), /—/);
});

test("the most variable camp is named and its spread marked", () => {
  const html = statsBody(stats(), filter);
  assert.match(html, /一番ばらつく区間: <strong>グロンプ<\/strong> ±2\.5 秒/);
  assert.match(html, /<td class="worst">±2\.5<\/td>/);
  assert.doesNotMatch(html, /[0-9]秒/);
  // Not the light red of the worst segment (that means slower than the
  // reference): a left bar on the row, named once in the line above the table
  // (no second badge in the table, DESIGN.md「色」).
  assert.doesNotMatch(html, /data-worst/);
  assert.match(html, /<tr data-most-variable title="一番ばらつく区間">\s*<td class="camp">グロンプ<\/td>/);
  assert.doesNotMatch(html, /variable-badge|ばらつき最大/);
  // No reference: no delta columns.
  assert.doesNotMatch(html, /お手本差/);
});

test("the overall time is a row of tiles, like the trend's", () => {
  const html = statsBody(stats(), filter);
  // The overall time is the last camp's kill.
  assert.match(html, /<p class="tiles-caption">総合タイム（グロンプの撃破）<\/p><div class="tiles">/);
  assert.match(html, /<span class="tile-label">平均（3 件）<\/span><strong>1:19\.0<\/strong><span class="tile-sub">ばらつき ±1\.0 秒<\/span>/);
  assert.match(html, /<span class="tile-label">ベスト<\/span><strong>1:18\.0<\/strong>/);
  assert.doesNotMatch(html, /stats-total/);
  const withRef = statsBody(stats({ rows: stats().rows.map((r) => ({ ...r, ref_kill: 77, kill_mean_delta: 2, kill_best_delta: 1 })) }), filter);
  assert.match(withRef, /平均（3 件）<\/span><strong>1:19\.0<\/strong><span class="tile-sub">お手本差 <span class="slower">\+2\.0<\/span><\/span>/);
  assert.match(withRef, /<span class="tile-label">お手本<\/span><strong>1:17\.0<\/strong>/);
});

test("reference deltas appear when a reference is selected", () => {
  const rows = [camp({ ref_kill: 77, kill_mean_delta: 2, kill_best_delta: 1, segment_mean_delta: 2 })];
  const html = statsBody(stats({ rows, most_variable: null }), filter);
  assert.match(html, /平均（3 件）<\/span><strong>[^<]+<\/strong><span class="tile-sub">お手本差 <span class="slower">\+2\.0<\/span>/);
  assert.match(html, /ベスト<\/span><strong>[^<]+<\/strong><span class="tile-sub">お手本差 <span class="slower">\+1\.0<\/span>/);
  assert.match(html, /colspan="5"/);
});

test("travel and fight say how many trials they come from", () => {
  const rows = [camp({ travel: { count: 2, best: 1, mean: 2, sd: 1 } })];
  const html = statsBody(stats({ rows, most_variable: null }), filter);
  assert.match(html, /2\.0 ±1\.0<span class="count">（2 件）<\/span>/);
});

test("aborted trials are counted in the header line only when included", () => {
  assert.match(statsBody(stats({ trials: 5, aborted: 2 }), { ...filter, include_aborted: true }), /完走 3 件、中断 2 件/);
  assert.match(statsBody(stats({ trials: 0 }), filter), /完走した試行がない/);
});

test("the count line names the period in one or two sentences (the details are in the guide)", () => {
  assert.equal(countLine(stats(), filter), `<p class="hint">完走 3 件を集計。</p>`);
  assert.match(countLine(stats(), { ...filter, period: { last: 10 } }), /^<p class="hint">直近 10 回の完走 3 件を集計。/);
  assert.match(countLine(stats(), { ...filter, period: "today" }), /^<p class="hint">今日の完走 3 件を集計。/);
  const both = countLine(stats({ excluded: 1, early_kills: 2 }), filter);
  assert.equal(both, `<p class="hint">完走 3 件を集計。集計から外した 1 件は数えず、湧く前の撃破（誤検出）がある 2 件は、その撃破から先を数えない。</p>`);
  assert.equal(both.match(/。/g)?.length, 2);
});

test("trials with a kill before its camp spawned are named", () => {
  assert.doesNotMatch(statsBody(stats(), filter), /湧く前/);
  assert.match(statsBody(stats({ early_kills: 3 }), filter), /湧く前の撃破（誤検出）がある 3 件は、その撃破から先を数えない/);
});
