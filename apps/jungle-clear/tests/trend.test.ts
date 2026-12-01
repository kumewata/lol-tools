// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import {
  type Trend,
  type TrendTrial,
  countOptions,
  segmentTable,
  trendChart,
  trendNote,
  trendTiles,
  trialDate,
  trialTable,
} from "../src/trend.ts";

const camps = ["blue", "gromp", "wolves"] as const;

const trial = (id: number, clear: number, over: Partial<TrendTrial> = {}): TrendTrial => ({
  id,
  number: id,
  started_at_ms: null,
  champion: "Talon",
  clear,
  segments: [clear - 100, 25, 20],
  excluded: false,
  ...over,
});

const trend = (over: Partial<Trend> = {}): Trend => ({
  route_id: "r",
  references: [],
  reference_id: null,
  trials: [trial(1, 130), trial(2, 126), trial(3, 128), trial(4, 120)],
  counted: 4,
  early_kills: 0,
  n: 2,
  first: 128,
  recent: 124,
  change: -4,
  best_id: 4,
  best: 120,
  latest_id: 4,
  reference: null,
  best_vs_reference: null,
  segments: camps.map((camp) => ({
    camp,
    first: 28,
    recent: 24,
    change: -4,
    best: 20,
    reference: null,
    recent_vs_reference: null,
  })),
  champions: ["Talon"],
  has_unknown_champion: false,
  ...over,
});

test("count choices keep the chosen one", () => {
  assert.deepEqual(countOptions(3).map(([v]) => v), ["1", "2", "3", "5", "10"]);
  assert.deepEqual(countOptions(4).map(([v]) => v), ["1", "2", "3", "4", "5", "10"]);
});

test("trials without a date show none", () => {
  assert.equal(trialDate(null), "");
  assert.match(trialDate(Date.UTC(2026, 10, 29, 3, 0)), /^11\/29 \d\d:\d\d$/);
});

test("tiles show first, recent with the change, and best", () => {
  const html = trendTiles(trend());
  assert.match(html, /最初の 2 回の平均<\/span><strong>2:08\.0/);
  assert.match(html, /直近の 2 回の平均<\/span><strong>2:04\.0<\/strong><span class="trend-tile-sub"><span class="faster">-4\.0<\/span> 秒/);
  assert.match(html, /ベスト<\/span><strong>2:00\.0<\/strong><\/div>/);
  assert.doesNotMatch(html, /お手本/);
  const withRef = trendTiles(trend({ reference: 117, best_vs_reference: 3 }));
  assert.match(withRef, /お手本差 <span class="slower">\+3\.0<\/span>/);
  assert.match(withRef, /お手本<\/span><strong>1:57\.0/);
});

test("one completed trial is not compared", () => {
  const one = trend({ trials: [trial(1, 125)], counted: 1, n: 0, first: null, recent: null, change: null, best_id: 1, best: 125, latest_id: 1 });
  const tiles = trendTiles(one);
  assert.doesNotMatch(tiles, /最初/);
  assert.match(tiles, /ベスト<\/span><strong>2:05\.0/);
  assert.match(trendNote(one, 3), /完走が 2 回以上要る/);
  // No first or recent columns.
  assert.doesNotMatch(segmentTable(one, [...camps]), /最初/);
  assert.match(trendChart(one, 600), /data-trial="1"/);
});

test("the note says when fewer than asked are compared and what is left out", () => {
  assert.match(trendNote(trend(), 3), /2 回ずつで比べる/);
  assert.doesNotMatch(trendNote(trend({ n: 3 }), 3), /回ずつ/);
  const t = trend({ trials: [...trend().trials, trial(5, 180, { excluded: true })], early_kills: 2 });
  const note = trendNote(t, 2);
  assert.match(note, /外す」を付けた 1 件は入れない/);
  assert.match(note, /誤検出）がある 2 件は入れない/);
});

test("the chart plots counted trials only, marking the best and the latest", () => {
  const t = trend({
    trials: [trial(1, 130), trial(2, 175, { excluded: true }), trial(3, 120), trial(4, 124)],
    best_id: 3,
    latest_id: 4,
    reference: 117,
  });
  const svg = trendChart(t, 600);
  assert.equal(svg.match(/<g class="point/g)?.length, 3);
  assert.doesNotMatch(svg, /data-trial="2"/);
  assert.match(svg, /class="point best" data-trial="3"/);
  assert.match(svg, /class="point latest" data-trial="4"/);
  assert.match(svg, /class="reference"/);
  assert.match(svg, /お手本 1:57\.0/);
  assert.match(svg, /width="600"/);
  assert.equal(trendChart(trend({ trials: [trial(1, 130, { excluded: true })], counted: 0 }), 600), "");
});

test("champion names are escaped in the chart", () => {
  const svg = trendChart(trend({ trials: [trial(1, 130, { champion: `<b>"x"` })] }), 600);
  assert.doesNotMatch(svg, /<b>/);
  assert.match(svg, /&#60;b&#62;&#34;x&#34;/);
});

test("segments name both camps and show the change and the reference", () => {
  const segments = trend().segments.map((s) => ({ ...s, reference: 21, recent_vs_reference: 3 }));
  const html = segmentTable(trend({ segments }), [...camps]);
  assert.match(html, /青バフ<span class="count">（湧きから）/);
  assert.match(html, /青バフ → グロンプ/);
  assert.match(html, /<th>最初 2 回<\/th><th>直近 2 回<\/th>/);
  assert.match(html, /直近−お手本/);
  assert.match(html, /<span class="slower">\+3\.0<\/span>/);
  assert.doesNotMatch(segmentTable(trend(), [...camps]), /直近−お手本/);
});

test("the trial table lists excluded trials, newest first, with the switch", () => {
  const t = trend({ trials: [trial(1, 130, { started_at_ms: 1 }), trial(2, 175, { excluded: true })], best_id: 1, latest_id: 1 });
  const html = trialTable(t, [...camps], () => false, true);
  assert.ok(html.indexOf('data-trend-row="2"') < html.indexOf('data-trend-row="1"'));
  assert.match(html, /<tr data-trend-row="2" class="excluded">/);
  assert.match(html, /集計外/);
  assert.match(html, /data-exclude="0" data-trial="2"[^>]*>集計に戻す/);
  assert.match(html, /data-exclude="1" data-trial="1"[^>]*>集計から外す/);
  assert.match(html, /<details class="trend-trials" open>/);
  assert.match(html, /「録画で見直す」でこの試行を開く/);
});
