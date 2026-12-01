// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import {
  type Trend,
  type TrendTrial,
  change,
  countOptions,
  includeSwitch,
  nextSegment,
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

/** The trend with a reference 117 and per-segment deltas to it. */
const withRef = (deltas = [0.2, 1.6, 0.9]) =>
  trend({
    reference: 117,
    best_vs_reference: 3,
    segments: trend().segments.map((s, i) => ({ ...s, reference: 21, recent_vs_reference: deltas[i] })),
  });

test("count choices keep the chosen one", () => {
  assert.deepEqual(countOptions(3).map(([v]) => v), ["1", "2", "3", "5", "10"]);
  assert.deepEqual(countOptions(4).map(([v]) => v), ["1", "2", "3", "4", "5", "10"]);
});

test("trials without a date show none", () => {
  assert.equal(trialDate(null), "");
  assert.match(trialDate(Date.UTC(2026, 10, 29, 3, 0)), /^11\/29 \d\d:\d\d$/);
});

test("a change against one's own runs has no faster or slower colour", () => {
  assert.equal(change(-4), "-4.0");
  assert.equal(change(2), "+2.0");
  assert.equal(change(0.3), `<span class="even">+0.3</span>`);
  assert.equal(change(null), "");
});

test("tiles lead with the recent average and say what each delta is against", () => {
  const html = trendTiles(withRef());
  // Recent first, then the best, the first runs and the reference.
  const order = ["直近 2 回の平均", "ベスト", "最初 2 回の平均", "お手本"].map((l) => html.indexOf(`>${l}<`));
  assert.deepEqual([...order].sort((a, b) => a - b), order);
  assert.ok(order.every((i) => i >= 0));
  assert.match(html, /直近 2 回の平均<\/span><strong>2:04\.0<\/strong><span class="trend-tile-sub">お手本差 <span class="slower">\+7\.0<\/span><\/span><span class="trend-tile-sub">最初から -4\.0<\/span>/);
  assert.match(html, /ベスト<\/span><strong>2:00\.0<\/strong><span class="trend-tile-sub">お手本差 <span class="slower">\+3\.0<\/span>/);
  assert.doesNotMatch(html, /秒/);
  // Without a reference there is no reference tile or delta.
  assert.doesNotMatch(trendTiles(trend()), /お手本/);
});

test("one completed trial is not compared", () => {
  const one = trend({ trials: [trial(1, 125)], counted: 1, n: 0, first: null, recent: null, change: null, best_id: 1, best: 125, latest_id: 1 });
  const tiles = trendTiles(one);
  assert.doesNotMatch(tiles, /最初/);
  assert.match(tiles, /ベスト<\/span><strong>2:05\.0/);
  assert.match(trendNote(one, 3), /完走が 2 回以上要る/);
  // No first or recent columns, no next line.
  assert.doesNotMatch(segmentTable(one, [...camps]), /最初/);
  assert.equal(nextSegment(one, [...camps]), "");
  const svg = trendChart(one, 600);
  assert.match(svg, /data-trial="1"/);
  assert.match(svg, />ベスト、最新</);
});

test("the note is short and says what is left out", () => {
  assert.match(trendNote(trend(), 3), /最初と直近を 2 回ずつで比べる/);
  assert.doesNotMatch(trendNote(trend({ n: 3 }), 3), /回ずつ/);
  const t = trend({ trials: [...trend().trials, trial(5, 180, { excluded: true })], early_kills: 2 });
  const note = trendNote(t, 2);
  assert.equal(note, `<p class="hint">完走 4 件（外した 1 件と、湧く前の撃破がある 2 件は入れない）。</p>`);
  // Sentences are joined without a space.
  assert.doesNotMatch(trendNote(trend(), 3), /。 /);
});

test("the chart marks the best and the latest by shape and name, and excluded trials by ×", () => {
  const t = trend({
    trials: [trial(1, 130), trial(2, 175, { excluded: true }), trial(3, 120), trial(4, 124)],
    best_id: 3,
    latest_id: 4,
    reference: 117,
  });
  const svg = trendChart(t, 600);
  assert.equal(svg.match(/<g class="point"/g)?.length, 3);
  assert.doesNotMatch(svg, /data-trial="2"/);
  assert.match(svg, /<title>#2 集計外<\/title>×/);
  // The best is a double circle, the latest a thick ring; neither by colour class.
  assert.match(svg, /data-trial="3"[^]*?class="mark-ring"[^]*?class="mark-fill"/);
  assert.match(svg, /data-trial="4"[^]*?class="mark-thick"/);
  assert.doesNotMatch(svg, /point (best|latest)/);
  assert.match(svg, /class="point-name"[^>]*>ベスト</);
  assert.match(svg, /class="point-name"[^>]*>最新</);
  assert.equal(svg.match(/class="focus-ring"/g)?.length, 3);
  assert.match(svg, /class="reference"/);
  assert.match(svg, />お手本<\/tspan><tspan[^>]*>1:57\.0</);
  assert.match(svg, /width="600"/);
  assert.equal(trendChart(trend({ trials: [trial(1, 130, { excluded: true })], counted: 0 }), 600), "");
});

test("the reference's name is right of the plot and points keep off the y axis", () => {
  // The best is the first trial, just above the reference (Kiba's case): its
  // name, the reference's and the y ticks used to overlap at the bottom left.
  const t = trend({ trials: [trial(1, 117.5), trial(2, 130), trial(3, 128)], best_id: 1, latest_id: 3, reference: 117 });
  const svg = trendChart(t, 600);
  const num = (re: RegExp) => Number(svg.match(re)?.[1]);
  const labelX = num(/class="reference-label" x="([\d.]+)"/);
  const lineEnd = num(/class="reference" x1="[\d.]+" x2="([\d.]+)"/);
  const lastX = num(/data-trial="3"[^]*?class="hit" cx="([\d.]+)"/);
  const firstX = num(/data-trial="1"[^]*?class="hit" cx="([\d.]+)"/);
  const tickX = num(/class="tick" x="([\d.]+)"[^>]*text-anchor="end"/);
  assert.ok(labelX > lineEnd && labelX > lastX + 12, `label at ${labelX}, line ends at ${lineEnd}`);
  assert.match(svg, /class="reference-label"[^>]*><tspan[^>]*>お手本<\/tspan><tspan[^>]*>1:57\.0<\/tspan>/);
  // The best's double circle (r 8) stays clear of the tick numbers.
  assert.ok(firstX - 8 > tickX + 4, `first point at ${firstX}, ticks end at ${tickX}`);
  assert.ok(labelX < 600);
});

test("the best's name is below its point, where the line never goes", () => {
  const t = trend({ trials: [trial(1, 117.5), trial(2, 130), trial(3, 128)], best_id: 1, latest_id: 3, reference: 117 });
  const svg = trendChart(t, 600);
  const pointY = Number(svg.match(/data-trial="1"[^]*?class="hit" cx="[\d.]+" cy="([\d.]+)"/)?.[1]);
  const nameY = Number(svg.match(/class="point-name" x="[\d.]+" y="([\d.]+)"[^>]*>ベスト</)?.[1]);
  assert.ok(nameY > pointY, `name at ${nameY}, point at ${pointY}`);
  // The latest's name stays above its point.
  const latestY = Number(svg.match(/data-trial="3"[^]*?class="hit" cx="[\d.]+" cy="([\d.]+)"/)?.[1]);
  const latestNameY = Number(svg.match(/class="point-name" x="[\d.]+" y="([\d.]+)"[^>]*>最新</)?.[1]);
  assert.ok(latestNameY < latestY);
});

test("the best's name clears the reference line just under the best point", () => {
  // Kiba's case: best 2:41.9, reference 2:41.0; the dashed line ran just above the name.
  const clears = [161.9, 175.1, 173.1, 171.4, 170.0, 173.1, 168.3, 169.5, 167.2, 166.8];
  const t = trend({ trials: clears.map((c, i) => trial(i + 1, c)), best_id: 1, latest_id: 10, reference: 161 });
  const svg = trendChart(t, 900);
  const refY = Number(svg.match(/class="reference" x1="[\d.]+" x2="[\d.]+" y1="([\d.]+)"/)?.[1]);
  const nameY = Number(svg.match(/class="point-name" x="[\d.]+" y="([\d.]+)"[^>]*>ベスト</)?.[1]);
  // The name's glyphs (about 11px above the baseline at 12px) start at least 8px below the line.
  assert.ok(nameY - 11 >= refY + 8, `name baseline ${nameY}, reference line ${refY}`);
});

test("champion names are escaped in the chart", () => {
  const svg = trendChart(trend({ trials: [trial(1, 130, { champion: `<b>"x"` })] }), 600);
  assert.doesNotMatch(svg, /<b>/);
  assert.match(svg, /&#60;b&#62;&#34;x&#34;/);
});

test("segments put own values, the reference, then the deltas, with the reference delta as the main one", () => {
  const html = segmentTable(withRef(), [...camps]);
  assert.match(html, /青バフ<span class="count">（湧きから）/);
  assert.match(html, /青バフ → グロンプ/);
  const heads = ["最初 2 回（秒）", "直近 2 回（秒）", "ベスト（秒）", "お手本（秒）", "直近−お手本", "最初から"].map((h) =>
    html.indexOf(`${h}</th>`),
  );
  assert.ok(heads.every((i) => i >= 0));
  assert.deepEqual([...heads].sort((a, b) => a - b), heads);
  assert.match(html, /<td class="group-start primary"><span class="slower">\+1\.6<\/span><\/td>/);
  // The change column has no faster / slower colour and cells have no unit.
  assert.match(html, /<td>-4\.0<\/td>/);
  assert.doesNotMatch(html, /秒<\/td>/);
  assert.doesNotMatch(segmentTable(trend(), [...camps]), /直近−お手本/);
});

test("the segment legend says both deltas grey out at 0.5 s and only the reference delta is coloured", () => {
  assert.match(
    segmentTable(withRef(), [...camps]),
    /<p class="legend">どの差も 0\.5 秒以下は誤差として灰色。赤と緑は「直近−お手本」だけで、「最初から」は自分どうしの差なので色を付けない。<\/p>/,
  );
  // Without a reference there is no coloured column to tell apart.
  assert.match(segmentTable(trend(), [...camps]), /<p class="legend">0\.5 秒以下は誤差として灰色。<\/p>/);
  const one = trend({ trials: [trial(1, 125)], counted: 1, n: 0, first: null, recent: null, change: null });
  assert.doesNotMatch(segmentTable(one, [...camps]), /class="legend"/);
});

test("the next line names the segment furthest behind the reference", () => {
  assert.match(nextSegment(withRef(), [...camps]), /次: <strong>青バフ → グロンプ<\/strong>（直近−お手本 <span class="slower">\+1\.6<\/span>）/);
  assert.match(nextSegment(withRef([0.2, 0.4, -1]), [...camps]), /0\.5 秒以内/);
  assert.equal(nextSegment(trend(), [...camps]), "");
});

test("the trial table puts the open button and the include switch on the left", () => {
  const t = trend({ trials: [trial(1, 130, { started_at_ms: 1 }), trial(2, 175, { excluded: true })], best_id: 1, latest_id: 1 });
  const html = trialTable(t, [...camps], () => false, true);
  assert.ok(html.indexOf('data-trend-row="2"') < html.indexOf('data-trend-row="1"'));
  assert.match(html, /<tr data-trend-row="2" class="excluded">/);
  assert.match(html, /集計外/);
  assert.match(html, /data-goto="2"[^>]*>#2<\/button>/);
  assert.match(html, /data-include="2" aria-label="#2 を集計に入れる"/);
  assert.match(html, /data-include="1" checked/);
  assert.doesNotMatch(html, /data-include="2" checked/);
  assert.ok(html.indexOf("集計に入れる</th>") < html.indexOf("日時</th>"));
  assert.match(html, /<summary>試行ごとのタイム（2 件）<\/summary>/);
  assert.match(html, /<details class="trend-trials" open>/);
  assert.match(html, /「録画で見直す」でこの試行を開く/);
  assert.doesNotMatch(html, /集計から外す|開く<\/button>/);
});

test("the include switch is a labelled checkbox", () => {
  assert.equal(
    includeSwitch(7, false, { text: "集計に入れる" }),
    `<label class="include" title="外すと推移と集計（自己ベスト・平均・ばらつき）に入れない。試行は残る"><input type="checkbox" data-include="7" checked /> 集計に入れる</label>`,
  );
  assert.doesNotMatch(includeSwitch(7, true), /checked/);
});
