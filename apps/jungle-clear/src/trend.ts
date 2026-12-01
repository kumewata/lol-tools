// The trend section: a route's clear time over its completed trials, the
// first trials against the latest, and the same per segment.
import { type Camp, CAMP_LABELS, clock, dateTime, delta } from "./splits.ts";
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

const seconds = (value: number | null) => (value === null ? "" : `${value.toFixed(1)}秒`);

/** A trial's date, blank for trials saved before the date was kept. */
export function trialDate(ms: number | null): string {
  return ms === null ? "" : dateTime(ms);
}

/** Round, readable steps for an axis spanning `span` seconds. */
function step(span: number): number {
  for (const s of [1, 2, 5, 10, 15, 30, 60]) if (span / s <= 5) return s;
  return 120;
}

/**
 * The clear time of each counted trial in the order played, as an SVG
 * `width` px wide: a line through the points, the reference as a dashed
 * line, the best and the latest marked. Each point carries `data-trial`.
 */
export function trendChart(trend: Trend, width: number): string {
  const points = trend.trials.filter((t) => !t.excluded);
  if (points.length === 0) return "";
  const height = 220;
  const pad = { left: 52, right: 16, top: 14, bottom: 30 };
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
  const x = (n: number) => pad.left + (last === first ? plotW / 2 : ((n - first) / (last - first)) * plotW);
  const y = (v: number) => pad.top + ((hi - v) / (hi - lo)) * plotH;
  const f = (v: number) => v.toFixed(1);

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
    xTicks.push(`<text class="tick" x="${f(x(n))}" y="${height - 10}" text-anchor="middle">${n}</text>`);
  }
  const reference =
    trend.reference === null
      ? ""
      : `<line class="reference" x1="${pad.left}" x2="${pad.left + plotW}" y1="${f(y(trend.reference))}" y2="${f(y(trend.reference))}"/>` +
        `<text class="reference-label" x="${pad.left + plotW}" y="${f(y(trend.reference) - 4)}" text-anchor="end">お手本 ${clock(trend.reference)}</text>`;
  const line =
    points.length > 1
      ? `<polyline class="line" points="${points.map((p) => `${f(x(p.number))},${f(y(p.clear))}`).join(" ")}"/>`
      : "";
  const dots = points
    .map((p) => {
      const kind = p.id === trend.best_id ? " best" : p.id === trend.latest_id ? " latest" : "";
      const label = [`#${p.number}`, trialDate(p.started_at_ms), p.champion, clock(p.clear)]
        .concat(p.id === trend.best_id ? ["ベスト"] : [], p.id === trend.latest_id ? ["最新"] : [])
        .filter(Boolean)
        .join(" ・ ");
      const r = kind ? 6 : 4;
      return `<g class="point${kind}" data-trial="${p.id}" tabindex="0" role="button" aria-label="${escape(label)}"><title>${escape(label)}（押すとこの試行へ）</title><circle class="hit" cx="${f(x(p.number))}" cy="${f(y(p.clear))}" r="12"/><circle cx="${f(x(p.number))}" cy="${f(y(p.clear))}" r="${r}"/></g>`;
    })
    .join("");
  return `<svg class="trend-chart" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" role="img" aria-label="クリアタイムの推移">
    ${yTicks.join("")}${xTicks.join("")}
    ${reference}${line}${dots}
  </svg>`;
}

function tile(label: string, value: string, sub = ""): string {
  return `<div class="trend-tile"><span class="trend-tile-label">${label}</span><strong>${value}</strong>${sub ? `<span class="trend-tile-sub">${sub}</span>` : ""}</div>`;
}

/** The numbers above the chart: first, recent, best, and the reference. */
export function trendTiles(trend: Trend): string {
  if (trend.counted === 0) return "";
  const tiles: string[] = [];
  if (trend.n > 0) {
    tiles.push(tile(`最初の ${trend.n} 回の平均`, clock(trend.first)));
    tiles.push(tile(`直近の ${trend.n} 回の平均`, clock(trend.recent), `${delta(trend.change)}${trend.change === null ? "" : " 秒"}`));
  }
  const bestRef = trend.best_vs_reference === null ? "" : `お手本差 ${delta(trend.best_vs_reference)} 秒`;
  tiles.push(tile("ベスト", clock(trend.best), bestRef));
  if (trend.reference !== null) tiles.push(tile("お手本", clock(trend.reference)));
  return `<div class="trend-tiles">${tiles.join("")}</div>`;
}

/** How many trials are counted and why some are not, in words. */
export function trendNote(trend: Trend, asked: number): string {
  const parts = [
    `完走 ${trend.counted} 件を記録順に並べる。クリアタイムは最後のキャンプの撃破の時刻（試行の開始から）。中断した試行は入れない。`,
  ];
  if (trend.counted === 1) parts.push("最初と直近を比べるには、完走が 2 回以上要る。");
  else if (trend.counted > 1 && trend.n < asked) {
    parts.push(`完走が ${trend.counted} 回なので、最初と直近は重ならないよう ${trend.n} 回ずつで比べる。`);
  }
  const excluded = trend.trials.length - trend.counted;
  if (excluded) parts.push(`「集計から外す」を付けた ${excluded} 件は入れない（下の表に残る）。`);
  if (trend.early_kills) parts.push(`キャンプが湧く前の撃破（誤検出）がある ${trend.early_kills} 件は入れない。`);
  return `<p class="hint">${parts.join(" ")}</p>`;
}

/** Per segment: first and recent averages, the change, the best, and the reference. */
export function segmentTable(trend: Trend, routeCamps: Camp[]): string {
  if (trend.counted === 0) return "";
  const hasRef = trend.segments.some((s) => s.reference !== null);
  const n = trend.n;
  const body = trend.segments
    .map(
      (s, i) => `<tr>
        <td class="camp">${i === 0 ? `${CAMP_LABELS[s.camp]}<span class="count">（湧きから）</span>` : `${CAMP_LABELS[routeCamps[i - 1] ?? s.camp]} → ${CAMP_LABELS[s.camp]}`}</td>
        ${n > 0 ? `<td>${seconds(s.first)}</td><td>${seconds(s.recent)}</td><td class="primary-col">${delta(s.change)}</td>` : ""}
        <td>${seconds(s.best)}</td>
        ${hasRef ? `<td>${seconds(s.reference)}</td>${n > 0 ? `<td>${delta(s.recent_vs_reference)}</td>` : ""}` : ""}
      </tr>`,
    )
    .join("");
  const head = [
    `<th class="camp">区間</th>`,
    n > 0 ? `<th>最初 ${n} 回</th><th>直近 ${n} 回</th><th title="直近の平均 − 最初の平均（−が速くなった）">変化</th>` : "",
    `<th title="区間ごとの一番速い値。同じ試行とは限らない">ベスト</th>`,
    hasRef ? `<th>お手本</th>${n > 0 ? `<th title="直近の平均 − お手本（＋がまだ遅い）">直近−お手本</th>` : ""}` : "",
  ].join("");
  return `<h3>区間ごとの変化</h3><div class="table-scroll"><table class="trend-segments">
    <thead><tr>${head}</tr></thead><tbody>${body}</tbody></table></div>
  <p class="legend">※ 区間は前のキャンプの撃破から、このキャンプの撃破まで（1 つ目は湧きの 0:55、グロンプは 1:07 から）。平均は秒。</p>`;
}

/**
 * Every trial on the trend, newest first, with its clear and segments and a
 * switch to leave it out of the trend and the stats.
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
        t.id === trend.best_id ? `<span class="trend-badge best">ベスト</span>` : "",
        t.id === trend.latest_id ? `<span class="trend-badge latest">最新</span>` : "",
      ].join("");
      return `<tr data-trend-row="${t.id}"${t.excluded ? ` class="excluded"` : ""}>
        <td class="camp">#${t.number}${marks}</td>
        <td class="text">${trialDate(t.started_at_ms)}</td>
        <td class="text">${escape(t.champion ?? "")}</td>
        <td class="clear">${clock(t.clear)}</td>
        ${t.segments.map((s, i) => `<td${i === 0 ? ` class="group-start"` : ""}>${s.toFixed(1)}</td>`).join("")}
        <td class="group-start text">
          <button type="button" class="link" data-exclude="${t.excluded ? "0" : "1"}" data-trial="${t.id}" title="${t.excluded ? "推移と集計にまた入れる" : "推移と集計（自己ベスト・平均・ばらつき）から外す。試行は残る"}">${t.excluded ? "集計に戻す" : "集計から外す"}</button>
          <button type="button" class="link" data-goto="${t.id}" title="${reviewable(t.id) ? "「これまでの試行」でこの試行を開く" : "「録画で見直す」でこの試行を開く"}">開く</button>
        </td>
      </tr>`;
    })
    .join("");
  return `<details class="trend-trials"${open ? " open" : ""}>
    <summary>試行ごとのタイム（${trend.trials.length} 件）・集計から外す</summary>
    <div class="table-scroll"><table class="trend-table">
      <thead><tr>
        <th class="camp">回</th><th class="text">日時</th><th class="text">チャンピオン</th><th>クリア</th>
        ${routeCamps.map((c, i) => `<th${i === 0 ? ` class="group-start"` : ""} title="${CAMP_LABELS[c]}までの区間（秒）">${CAMP_LABELS[c]}</th>`).join("")}
        <th class="group-start text"></th>
      </tr></thead>
      <tbody>${rows}</tbody>
    </table></div>
  </details>`;
}
