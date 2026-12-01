// The trend section: a route's clear time over its completed trials, the
// first trials against the latest, and the same per segment.
import { type Camp, CAMP_LABELS, NOISE, clock, dateTime, delta } from "./splits.ts";
import type { ChampionFilter } from "./stats.ts";

// Mirrors the Rust types in src-tauri/src/trend.rs and `TrendView` in src-tauri/src/lib.rs.
export type TrendFilter = { route: string | null; champion: ChampionFilter; n: number; reference: string | null };
export type TrendTrial = {
  id: number;
  number: number;
  started_at_ms: number | null;
  champion: string | null;
  clear: number;
  segments: number[];
  excluded: boolean;
};
export type SegmentTrend = {
  camp: Camp;
  first: number | null;
  recent: number | null;
  change: number | null;
  best: number | null;
  reference: number | null;
  recent_vs_reference: number | null;
};
export type Trend = {
  route_id: string;
  references: { id: string; name: string; champion: string | null }[];
  reference_id: string | null;
  trials: TrendTrial[];
  counted: number;
  early_kills: number;
  n: number;
  first: number | null;
  recent: number | null;
  change: number | null;
  best_id: number | null;
  best: number | null;
  latest_id: number | null;
  reference: number | null;
  best_vs_reference: number | null;
  segments: SegmentTrend[];
  champions: string[];
  has_unknown_champion: boolean;
};

/** The choices of how many trials the first and recent averages take. */
export function countOptions(n: number): [string, string][] {
  const counts = [...new Set([1, 2, 3, 5, 10, n])].sort((a, b) => a - b);
  return counts.map((c) => [String(c), `${c} 回`]);
}

// Without the DOM, so the tests can run it.
function escape(text: string): string {
  return text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
}

/** Seconds in a table cell: the unit is in the column head. */
const secs = (value: number | null) => (value === null ? "" : value.toFixed(1));

/**
 * A signed change against one's own earlier runs: no faster / slower colour,
 * which means "against the reference" (DESIGN.md「色」). Noise is grey as in
 * `delta`.
 */
export function change(seconds: number | null): string {
  if (seconds === null) return "";
  const sign = seconds > 0 ? "+" : "";
  const text = `${sign}${seconds.toFixed(1)}`;
  return Math.abs(seconds) <= NOISE ? `<span class="even">${text}</span>` : text;
}

/** A trial's date, blank for trials saved before the date was kept. */
export function trialDate(ms: number | null): string {
  return ms === null ? "" : dateTime(ms);
}

/** Round, readable steps for an axis spanning `span` seconds. */
function step(span: number): number {
  for (const s of [1, 2, 5, 10, 15, 30, 60]) if (span / s <= 5) return s;
  return 120;
}

/** What a point on the chart is called, for its tooltip and screen readers. */
function pointLabel(trend: Trend, p: TrendTrial): string {
  const marks = [p.id === trend.best_id ? "ベスト" : "", p.id === trend.latest_id ? "最新" : ""].filter(Boolean);
  const head = [`#${p.number}`, trialDate(p.started_at_ms), p.champion ?? "", clock(p.clear)].filter(Boolean).join(" ");
  return marks.length ? `${head}（${marks.join("、")}）` : head;
}

/**
 * The clear time of each counted trial in the order played, as an SVG
 * `width` px wide: a line through the points, the reference as a dashed
 * line. The best is a double circle and the latest a thick ring, each with
 * its name beside it; an excluded trial leaves a small × on the axis. Each
 * point carries `data-trial`.
 */
export function trendChart(trend: Trend, width: number): string {
  const points = trend.trials.filter((t) => !t.excluded);
  if (points.length === 0) return "";
  const height = 230;
  // The right pad holds the reference's name, outside the plot, so it never
  // sits on the points or the y ticks.
  const pad = { left: 52, right: trend.reference === null ? 16 : 64, top: 24, bottom: 32 };
  // Points keep this far from the plot's sides, clear of the tick numbers.
  const inset = 14;
  const plotW = Math.max(width - pad.left - pad.right, 40);
  const plotH = height - pad.top - pad.bottom;
  const values = points.map((p) => p.clear);
  if (trend.reference !== null) values.push(trend.reference);
  let lo = Math.min(...values);
  let hi = Math.max(...values);
  const margin = Math.max((hi - lo) * 0.1, 1);
  lo -= margin;
  hi += margin;
  const yStep = step(hi - lo);
  lo = Math.floor(lo / yStep) * yStep;
  hi = Math.ceil(hi / yStep) * yStep;
  const first = trend.trials[0].number;
  const last = trend.trials[trend.trials.length - 1].number;
  const spanW = Math.max(plotW - 2 * inset, 0);
  const x = (n: number) => pad.left + inset + (last === first ? spanW / 2 : ((n - first) / (last - first)) * spanW);
  const y = (v: number) => pad.top + ((hi - v) / (hi - lo)) * plotH;
  const f = (v: number) => v.toFixed(1);
  const bottom = pad.top + plotH;

  const yTicks: string[] = [];
  for (let v = lo; v <= hi + 1e-9; v += yStep) {
    yTicks.push(
      `<line class="grid" x1="${pad.left}" x2="${pad.left + plotW}" y1="${f(y(v))}" y2="${f(y(v))}"/>` +
        `<text class="tick" x="${pad.left - 6}" y="${f(y(v) + 4)}" text-anchor="end">${clock(v).replace(/\.0$/, "")}</text>`,
    );
  }
  const xEvery = Math.max(1, Math.ceil((last - first + 1) / Math.max(2, Math.floor(plotW / 48))));
  const xTicks: string[] = [];
  for (let n = first; n <= last; n += xEvery) {
    xTicks.push(`<text class="tick" x="${f(x(n))}" y="${height - 8}" text-anchor="middle">${n}</text>`);
  }
  const reference =
    trend.reference === null
      ? ""
      : `<line class="reference" x1="${pad.left}" x2="${pad.left + plotW}" y1="${f(y(trend.reference))}" y2="${f(y(trend.reference))}"/>` +
        `<text class="reference-label" x="${pad.left + plotW + 6}" y="${f(y(trend.reference) - 3)}" text-anchor="start"><tspan>お手本</tspan><tspan x="${pad.left + plotW + 6}" dy="1.2em">${clock(trend.reference)}</tspan></text>`;
  const line =
    points.length > 1
      ? `<polyline class="line" points="${points.map((p) => `${f(x(p.number))},${f(y(p.clear))}`).join(" ")}"/>`
      : "";
  // Excluded trials keep their place on the axis, so the gap they leave is explained.
  const gaps = trend.trials
    .filter((t) => t.excluded)
    .map(
      (t) =>
        `<text class="excluded-mark" x="${f(x(t.number))}" y="${f(bottom - 4)}" text-anchor="middle"><title>#${t.number} 集計外</title>×</text>`,
    )
    .join("");
  const dots = points
    .map((p) => {
      const cx = f(x(p.number));
      const cy = f(y(p.clear));
      const best = p.id === trend.best_id;
      const latest = p.id === trend.latest_id;
      const shape = best
        ? `<circle class="mark-ring" cx="${cx}" cy="${cy}" r="8"/><circle class="mark-fill" cx="${cx}" cy="${cy}" r="4"/>`
        : latest
          ? `<circle class="mark-thick" cx="${cx}" cy="${cy}" r="6"/>`
          : `<circle class="mark" cx="${cx}" cy="${cy}" r="4"/>`;
      const label = pointLabel(trend, p);
      return `<g class="point" data-trial="${p.id}" tabindex="0" role="button" aria-label="${escape(label)}"><title>${escape(label)}。押すとこの試行を開く</title><circle class="hit" cx="${cx}" cy="${cy}" r="12"/><circle class="focus-ring" cx="${cx}" cy="${cy}" r="${best ? 12 : 10}"/>${shape}</g>`;
    })
    .join("");
  // Names of the special points. The best is the lowest point, so the line
  // only rises from it: its name goes below (right of it when that would
  // reach the x axis). The latest's name goes above unless that leaves the plot.
  const names: string[] = [];
  const bestP = points.find((p) => p.id === trend.best_id);
  const latestP = points.find((p) => p.id === trend.latest_id);
  const refY = trend.reference === null ? null : y(trend.reference);
  const name = (p: TrendTrial, text: string, place: "above" | "below") => {
    const px = x(p.number);
    const py = y(p.clear);
    // Below the point; when the reference line runs between the point and the
    // name, the name goes far enough below it that 8px separate the dashes
    // from the glyphs (about 11px above the baseline).
    let below = py + 24;
    if (refY !== null && refY > py && refY < below + 2) below = Math.max(below, refY + 19);
    if (place === "below" && below > bottom - 4) {
      // Beside the point instead; left of it near the right edge, where the reference's name is.
      const left = px > pad.left + plotW - 60;
      names.push(
        `<text class="point-name" x="${f(left ? px - 12 : px + 12)}" y="${f(py + 4)}" text-anchor="${left ? "end" : "start"}">${text}</text>`,
      );
      return;
    }
    const anchor = px > pad.left + plotW - 30 ? "end" : px < pad.left + 30 ? "start" : "middle";
    // A name at the left edge starts at the point's left side, not its centre.
    const nx = anchor === "start" ? px - 8 : anchor === "end" ? px + 8 : px;
    names.push(
      `<text class="point-name" x="${f(nx)}" y="${f(place === "below" ? below : py - 13)}" text-anchor="${anchor}">${text}</text>`,
    );
  };
  if (bestP && latestP && bestP === latestP) name(bestP, "ベスト、最新", "below");
  else {
    if (bestP) name(bestP, "ベスト", "below");
    if (latestP) name(latestP, "最新", y(latestP.clear) - 13 < pad.top - 8 ? "below" : "above");
  }
  return `<svg class="trend-chart" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" role="img" aria-label="クリアタイムの推移">
    ${yTicks.join("")}${xTicks.join("")}
    ${reference}${line}${gaps}${dots}${names.join("")}
  </svg>`;
}

function tile(label: string, value: string, subs: string[] = []): string {
  return `<div class="trend-tile"><span class="trend-tile-label">${label}</span><strong>${value}</strong>${subs
    .map((s) => `<span class="trend-tile-sub">${s}</span>`)
    .join("")}</div>`;
}

const diff = (a: number | null, b: number | null) => (a === null || b === null ? null : a - b);

/** The numbers above the chart: the recent average and the best against the reference first. */
export function trendTiles(trend: Trend): string {
  if (trend.counted === 0) return "";
  const vsRef = (v: number | null) => (trend.reference === null || v === null ? [] : [`お手本差 ${delta(diff(v, trend.reference))}`]);
  const tiles: string[] = [];
  if (trend.n > 0) {
    tiles.push(
      tile(`直近 ${trend.n} 回の平均`, clock(trend.recent), [...vsRef(trend.recent), `最初から ${change(trend.change)}`]),
    );
  }
  tiles.push(tile("ベスト", clock(trend.best), vsRef(trend.best)));
  if (trend.n > 0) tiles.push(tile(`最初 ${trend.n} 回の平均`, clock(trend.first)));
  if (trend.reference !== null) tiles.push(tile("お手本", clock(trend.reference)));
  return `<div class="trend-tiles">${tiles.join("")}</div>`;
}

/** How many trials are counted, in one or two sentences; the definitions are in the guide. */
export function trendNote(trend: Trend, asked: number): string {
  const excluded = trend.trials.length - trend.counted;
  const left = [
    excluded ? `外した ${excluded} 件` : "",
    trend.early_kills ? `湧く前の撃破がある ${trend.early_kills} 件` : "",
  ].filter(Boolean);
  const parts = [`完走 ${trend.counted} 件${left.length ? `（${left.join("と、")}は入れない）` : ""}。`];
  if (trend.counted === 1) parts.push("最初と直近を比べるには、完走が 2 回以上要る。");
  else if (trend.counted > 1 && trend.n < asked) {
    parts.push(`完走が ${trend.counted} 回なので、最初と直近を ${trend.n} 回ずつで比べる。`);
  }
  return `<p class="hint">${parts.join("")}</p>`;
}

/** The segment furthest behind the reference on the recent average, as the next thing to check. */
export function nextSegment(trend: Trend, routeCamps: Camp[]): string {
  if (trend.n === 0) return "";
  let worst = -1;
  trend.segments.forEach((s, i) => {
    const d = s.recent_vs_reference;
    if (d !== null && d > NOISE && (worst < 0 || d > trend.segments[worst].recent_vs_reference!)) worst = i;
  });
  if (worst < 0) {
    return trend.segments.some((s) => s.recent_vs_reference !== null)
      ? `<p class="loss">どの区間も、直近の平均とお手本の差が 0.5 秒以内。</p>`
      : "";
  }
  const s = trend.segments[worst];
  return `<p class="loss">次: <strong>${segmentName(s.camp, worst, routeCamps)}</strong>（直近−お手本 ${delta(s.recent_vs_reference)}）。録画で移動と戦闘のどちらで遅れたかを確かめる。</p>`;
}

function segmentName(camp: Camp, i: number, routeCamps: Camp[]): string {
  return i === 0 ? `${CAMP_LABELS[camp]}（湧きから）` : `${CAMP_LABELS[routeCamps[i - 1] ?? camp]} → ${CAMP_LABELS[camp]}`;
}

/**
 * Per segment: own averages and best, the reference, then the deltas —
 * against the reference (the main one) and against one's first runs.
 */
export function segmentTable(trend: Trend, routeCamps: Camp[]): string {
  if (trend.counted === 0) return "";
  const hasRef = trend.segments.some((s) => s.reference !== null);
  const n = trend.n;
  const body = trend.segments
    .map(
      (s, i) => `<tr>
        <td class="camp">${i === 0 ? `${CAMP_LABELS[s.camp]}<span class="count">（湧きから）</span>` : segmentName(s.camp, i, routeCamps)}</td>
        ${n > 0 ? `<td class="group-start">${secs(s.first)}</td><td>${secs(s.recent)}</td>` : ""}
        <td${n > 0 ? "" : ` class="group-start"`}>${secs(s.best)}</td>
        ${hasRef ? `<td class="group-start">${secs(s.reference)}</td>` : ""}
        ${n > 0 && hasRef ? `<td class="group-start primary">${delta(s.recent_vs_reference)}</td>` : ""}
        ${n > 0 ? `<td${hasRef ? "" : ` class="group-start"`}>${change(s.change)}</td>` : ""}
      </tr>`,
    )
    .join("");
  const head = [
    `<th class="camp">区間</th>`,
    n > 0 ? `<th class="group-start">最初 ${n} 回（秒）</th><th>直近 ${n} 回（秒）</th>` : "",
    `<th${n > 0 ? "" : ` class="group-start"`} title="区間ごとの一番速い値。同じ試行とは限らない">ベスト（秒）</th>`,
    hasRef ? `<th class="group-start">お手本（秒）</th>` : "",
    n > 0 && hasRef ? `<th class="group-start primary" title="直近の平均 − お手本（＋がまだ遅い）">直近−お手本</th>` : "",
    n > 0 ? `<th${hasRef ? "" : ` class="group-start"`} title="直近の平均 − 最初の平均（−が速くなった）">最初から</th>` : "",
  ].join("");
  // Both deltas grey out by the same rule; only the one against the reference
  // is coloured (DESIGN.md「色」), so the legend says why 最初から is black.
  const legend =
    n === 0
      ? ""
      : hasRef
        ? `<p class="legend">どの差も 0.5 秒以下は誤差として灰色。赤と緑は「直近−お手本」だけで、「最初から」は自分どうしの差なので色を付けない。</p>`
        : `<p class="legend">0.5 秒以下は誤差として灰色。</p>`;
  return `<h3>区間ごとの変化</h3>${nextSegment(trend, routeCamps)}<div class="table-scroll"><table class="trend-segments">
    <thead><tr>${head}</tr></thead><tbody>${body}</tbody></table></div>${legend}`;
}

/** The "集計に入れる" switch of a finished trial; unchecked leaves it out of the stats and the trend. */
export function includeSwitch(id: number, excluded: boolean, label: { text?: string; aria?: string } = {}): string {
  const aria = label.aria ? ` aria-label="${escape(label.aria)}"` : "";
  return `<label class="include" title="外すと推移と集計（自己ベスト・平均・ばらつき）に入れない。試行は残る"><input type="checkbox" data-include="${id}"${excluded ? "" : " checked"}${aria} />${label.text ? ` ${label.text}` : ""}</label>`;
}

/**
 * Every trial on the trend, newest first, with its clear and segments. The
 * number opens the trial; the switch next to it leaves it out of the trend
 * and the stats.
 */
export function trialTable(
  trend: Trend,
  routeCamps: Camp[],
  reviewable: (id: number) => boolean,
  open: boolean,
): string {
  if (trend.trials.length === 0) return "";
  const rows = [...trend.trials]
    .reverse()
    .map((t) => {
      const marks = [
        t.excluded ? `<span class="excluded-badge" title="推移と集計に入れていない">集計外</span>` : "",
        t.id === trend.best_id ? `<span class="trend-badge">ベスト</span>` : "",
        t.id === trend.latest_id ? `<span class="trend-badge">最新</span>` : "",
      ].join("");
      const where = reviewable(t.id) ? "「これまでの試行」" : "「録画で見直す」";
      return `<tr data-trend-row="${t.id}"${t.excluded ? ` class="excluded"` : ""}>
        <td class="camp"><button type="button" class="link trial-no" data-goto="${t.id}" title="${where}でこの試行を開く">#${t.number}</button>${marks}</td>
        <td class="include-cell">${includeSwitch(t.id, t.excluded, { aria: `#${t.number} を集計に入れる` })}</td>
        <td class="text">${trialDate(t.started_at_ms)}</td>
        <td class="text">${escape(t.champion ?? "")}</td>
        <td class="clear group-start">${clock(t.clear)}</td>
        ${t.segments.map((s) => `<td>${s.toFixed(1)}</td>`).join("")}
      </tr>`;
    })
    .join("");
  return `<details class="trend-trials"${open ? " open" : ""}>
    <summary>試行ごとのタイム（${trend.trials.length} 件）</summary>
    <div class="table-scroll"><table class="trend-table">
      <thead><tr>
        <th class="camp">回</th><th class="text" title="外すと推移と集計に入れない">集計に入れる</th><th class="text">日時</th><th class="text">チャンピオン</th><th class="group-start">クリア</th>
        ${routeCamps.map((c) => `<th title="${CAMP_LABELS[c]}までの区間">${CAMP_LABELS[c]}（秒）</th>`).join("")}
      </tr></thead>
      <tbody>${rows}</tbody>
    </table></div>
  </details>`;
}
