// The stats section: per-camp personal best, mean and spread of the route's trials.
import { type Camp, CAMP_LABELS, cellSeconds, clock, delta, duration, tile, tileRow } from "./splits.ts";

// Mirrors the Rust types in src-tauri/src/stats.rs.
export type ChampionFilter = "all" | "unknown" | { is: string };
export type Period = "all" | "today" | { last: number };
export type StatsFilter = { champion: ChampionFilter; period: Period; include_aborted: boolean };
export type Summary = { count: number; best: number; mean: number; sd: number | null };
export type CampStats = {
  camp: Camp;
  kill: Summary | null;
  segment: Summary | null;
  travel: Summary | null;
  fight: Summary | null;
  ref_kill: number | null;
  ref_segment: number | null;
  kill_mean_delta: number | null;
  kill_best_delta: number | null;
  segment_mean_delta: number | null;
};
export type Stats = {
  trials: number;
  aborted: number;
  early_kills: number;
  /** Trials left out by hand ("集計から外す"). */
  excluded: number;
  rows: CampStats[];
  most_variable: number | null;
  champions: string[];
  has_unknown_champion: boolean;
};

/** The choices of the period filter, as select values. */
export const PERIODS: [string, string][] = [
  ["all", "すべて"],
  ["today", "今日"],
  ["last:10", "直近 10 回"],
  ["last:30", "直近 30 回"],
];

export function periodValue(period: Period): string {
  return typeof period === "string" ? period : `last:${period.last}`;
}

export function parsePeriod(value: string): Period {
  if (value === "today") return "today";
  const last = /^last:(\d+)$/.exec(value);
  return last ? { last: Number(last[1]) } : "all";
}

export function championValue(champion: ChampionFilter): string {
  return typeof champion === "string" ? champion : `is:${champion.is}`;
}

export function parseChampion(value: string): ChampionFilter {
  if (value === "unknown") return "unknown";
  return value.startsWith("is:") ? { is: value.slice(3) } : "all";
}

/** The champion filter's choices: all, each champion seen, and unknown when some trial has none. */
export function championOptions(
  stats: Pick<Stats, "champions" | "has_unknown_champion">,
  selected: ChampionFilter,
): [string, string][] {
  const names = [...stats.champions];
  if (typeof selected !== "string" && !names.includes(selected.is)) names.push(selected.is);
  const options: [string, string][] = [["all", "すべて"], ...names.map((n): [string, string] => [`is:${n}`, n])];
  if (stats.has_unknown_champion || selected === "unknown") options.push(["unknown", "不明"]);
  return options;
}

/**
 * "±1.4" in a table cell (the unit is in the head), "±1.4 秒" in a sentence,
 * or a dash when one value has no spread.
 */
export function spread(s: Summary | null, unit = false): string {
  if (!s) return "";
  if (s.sd === null) return `<span class="gap" title="1 件だけなのでばらつきは出ない">—</span>`;
  return `±${s.sd.toFixed(1)}${unit ? " 秒" : ""}`;
}

/** Mean ± spread of a part that only some trials have, with how many: "2.1 ±0.4（3 件）". */
function partCell(s: Summary | null, of: number): string {
  if (!s) return of ? `<span class="gap" title="殴り始めのある試行がない（録画で A を打つか、被弾を検知できると出る）">—</span>` : "";
  const sd = s.sd === null ? "" : ` ±${s.sd.toFixed(1)}`;
  return `${cellSeconds(s.mean)}${sd}<span class="count">（${s.count} 件）</span>`;
}

/** Whose trials are counted, in words. */
export function countLine(stats: Stats, filter: StatsFilter): string {
  const completed = stats.trials - stats.aborted;
  const aborted = filter.include_aborted ? `、中断 ${stats.aborted} 件（到達したキャンプまで）` : "";
  const early = stats.early_kills
    ? `キャンプが湧く前の撃破（誤検出）がある ${stats.early_kills} 件は、その撃破から先を数えない。`
    : "";
  const excluded = stats.excluded ? `集計から外した ${stats.excluded} 件は数えない。` : "";
  return `<p class="hint">完走 ${completed} 件${aborted}を集計。各キャンプの件数は、そのキャンプまで来た試行の数。${early}${excluded}</p>`;
}

/** What "last N" counts from, which depends on the aborted switch. */
export function periodNote(filter: StatsFilter): string {
  if (typeof filter.period === "string") return "";
  const from = filter.include_aborted ? "完走と中断を合わせた試行" : "完走した試行";
  return `直近 ${filter.period.last} 回は、${from}の新しい方から数える。湧く前の撃破しかない試行（有効な撃破が 0 の試行）は数に入らない。`;
}

/**
 * Overall time (the last camp's kill) as tiles, the same as the trend's: the
 * mean against the reference first, then the best, then the reference.
 */
function totalTiles(rows: CampStats[], hasRef: boolean): string {
  const last = rows[rows.length - 1];
  const total = last?.kill;
  if (!total) return `<p class="hint">総合タイムは、最後のキャンプまで来た試行があると出る。</p>`;
  const vsRef = (d: number | null) => (hasRef ? [`お手本差 ${delta(d)}`] : []);
  const tiles = [
    tile(`平均（${total.count} 件）`, clock(total.mean), [...vsRef(last.kill_mean_delta), `ばらつき ${spread(total, true)}`]),
    tile("ベスト", clock(total.best), vsRef(last.kill_best_delta)),
  ];
  if (hasRef && last.ref_kill !== null) tiles.push(tile("お手本", clock(last.ref_kill)));
  return `<p class="tiles-caption">総合タイム（${CAMP_LABELS[last.camp]}の撃破）</p>${tileRow(tiles)}`;
}

/** Names the camp whose segment varies the most. */
function variableLine(stats: Stats): string {
  if (stats.most_variable === null) {
    return stats.trials ? `<p class="hint">ばらつきは 2 件以上で出る。</p>` : "";
  }
  const row = stats.rows[stats.most_variable];
  const segment = row.segment!;
  return `<p class="loss">一番ばらつく区間: <strong>${CAMP_LABELS[row.camp]}</strong> ${spread(segment, true)}（平均 ${duration(segment.mean)}、ベスト ${duration(segment.best)}）</p>`;
}

export function statsBody(stats: Stats, filter: StatsFilter): string {
  if (stats.trials === 0) {
    return `<p class="hint">絞り込みに合う${filter.include_aborted ? "" : "完走した"}試行がない。${periodNote(filter)}</p>`;
  }
  const hasRef = stats.rows.some((r) => r.ref_kill !== null);
  const body = stats.rows
    .map((r, i) => {
      const kill = r.kill;
      const segment = r.segment;
      const count = kill?.count ?? 0;
      const most = i === stats.most_variable;
      // The camp is named in the line above the table; the row only gets a bar.
      return `<tr${most ? ` data-most-variable title="一番ばらつく区間"` : ""}>
        <td class="camp">${CAMP_LABELS[r.camp]}</td>
        <td>${count}</td>
        <td class="group-start">${kill ? clock(kill.best) : ""}</td>
        <td>${kill ? clock(kill.mean) : ""}</td>
        <td>${spread(kill)}</td>
        ${hasRef ? `<td class="primary">${delta(r.kill_mean_delta)}</td><td>${delta(r.kill_best_delta)}</td>` : ""}
        <td class="group-start">${segment ? cellSeconds(segment.best) : ""}</td>
        <td>${segment ? cellSeconds(segment.mean) : ""}</td>
        <td${most ? ` class="worst"` : ""}>${spread(segment)}</td>
        ${hasRef ? `<td>${delta(r.segment_mean_delta)}</td>` : ""}
        <td class="group-start">${partCell(r.travel, count)}</td>
        <td>${partCell(r.fight, count)}</td>
      </tr>`;
    })
    .join("");
  const refHead = (title: string, label: string) => (hasRef ? `<th title="${title}">${label}</th>` : "");
  const note = periodNote(filter);
  return `${totalTiles(stats.rows, hasRef)}${variableLine(stats)}${countLine(stats, filter)}${note ? `<p class="hint">${note}</p>` : ""}<div class="table-scroll"><table class="stats">
    <thead><tr>
      <th rowspan="2" class="camp">キャンプ</th>
      <th rowspan="2" title="このキャンプを倒した試行の数">件数</th>
      <th colspan="${hasRef ? 5 : 3}" class="group group-start" title="試行の開始からの撃破時刻">撃破（累計）</th>
      <th colspan="${hasRef ? 4 : 3}" class="group group-start" title="前の撃破（1 つ目はキャンプの出現）からこのキャンプの撃破まで">区間</th>
      <th colspan="2" class="group group-start" title="殴り始めのある試行だけで出す。括弧は件数">移動・戦闘（平均 ± ばらつき）</th>
    </tr><tr>
      <th class="group-start">ベスト</th><th>平均</th><th title="標準偏差。平均からふだんどれだけぶれるか">ばらつき（秒）</th>
      ${refHead("平均の撃破時刻がお手本より何秒遅いか（＋が遅れ）", "お手本差（平均）")}
      ${refHead("自己ベストの撃破時刻がお手本より何秒遅いか（＋が遅れ）", "お手本差（ベスト）")}
      <th class="group-start">ベスト（秒）</th><th>平均（秒）</th><th title="標準偏差。一番大きいキャンプの行に左の太線を付ける">ばらつき（秒）</th>
      ${refHead("平均の区間がお手本の区間より何秒長いか（＋が遅れ）", "お手本差（平均）")}
      <th class="group-start" title="前の撃破から殴り始めまで">移動（秒）</th><th title="殴り始めから撃破まで">戦闘（秒）</th>
    </tr></thead>
    <tbody>${body}</tbody>
  </table></div>
  <p class="legend">※ ばらつきは標準偏差（秒）。平均 ± ばらつきの幅に、だいたい 3 回に 2 回が入る。累計のばらつきは前のキャンプの分も積み上がるので、キャンプごとの安定は区間のばらつきで見る。</p>`;
}
