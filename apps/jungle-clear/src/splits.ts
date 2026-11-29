// The split table, shared by the trial history and the recording review.
// Mirrors the Rust `SplitRow` in src-tauri/src/compare.rs.
export type Camp = "blue" | "gromp" | "wolves" | "raptors" | "red" | "krugs" | "scuttle";
export type Status = "in_progress" | "completed" | "aborted";
export type SplitRow = {
  camp: Camp;
  kill: number | null;
  segment: number | null;
  hit: number | null;
  travel: number | null;
  fight: number | null;
  ref_kill: number | null;
  ref_segment: number | null;
  ref_travel: number | null;
  ref_fight: number | null;
  segment_delta: number | null;
  total_delta: number | null;
  hit_delta: number | null;
  travel_delta: number | null;
  fight_delta: number | null;
};

export const CAMP_LABELS: Record<Camp, string> = {
  blue: "青バフ",
  gromp: "グロンプ",
  wolves: "ウルフ",
  raptors: "ラプター",
  red: "赤バフ",
  krugs: "クルーグ",
  scuttle: "スカトル",
};
export const STATUS_LABELS: Record<Status, string> = {
  in_progress: "計測中",
  completed: "完走",
  aborted: "中断",
};

const pad = (n: number) => String(n).padStart(2, "0");

/** Local "11:24" of a wall-clock time in ms since the Unix epoch. */
export function hourMinute(ms: number): string {
  const d = new Date(ms);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** Local "11/29 11:24", or "日時不明" for a trial saved before its start was kept. */
export function dateTime(ms: number | null | undefined): string {
  if (ms == null) return "日時不明";
  const d = new Date(ms);
  return `${d.getMonth() + 1}/${d.getDate()} ${hourMinute(ms)}`;
}

export function clock(seconds: number | null): string {
  if (seconds === null) return "--:--.-";
  // Round first so 119.96 reads 2:00.0, not 1:60.0 (which parses back as an error).
  const tenths = Math.round(seconds * 10);
  const m = Math.floor(tenths / 600);
  const s = ((tenths - m * 600) / 10).toFixed(1).padStart(4, "0");
  return `${m}:${s}`;
}

export function duration(seconds: number | null): string {
  return seconds === null ? "" : `${seconds.toFixed(1)}秒`;
}

export function delta(seconds: number | null): string {
  if (seconds === null) return "";
  const cls = seconds > 0.05 ? "slower" : seconds < -0.05 ? "faster" : "even";
  const sign = seconds > 0 ? "+" : "";
  return `<span class="${cls}">${sign}${seconds.toFixed(1)}</span>`;
}

export function escapeHtml(text: string): string {
  const el = document.createElement("span");
  el.textContent = text;
  return el.innerHTML;
}

const NO_DATA = `<span class="no-data">データなし</span>`;

/** A reference-side cell: empty without a reference, "データなし" when the reference has no hits. */
function refCell(row: SplitRow, value: string | null): string {
  if (row.ref_kill === null) return "";
  return value ?? NO_DATA;
}

/** Extra columns a caller appends to the split table (header HTML, cell HTML). */
export type ExtraColumn<R> = { head: string; cell: (row: R) => string };
export type SplitTableOptions<R> = {
  extra?: ExtraColumn<R>[];
  /** Attributes (HTML) for each `<tr>` of the body, e.g. a class and data-*. */
  rowAttrs?: (row: R) => string;
};

/** The latest cumulative delta; at the route's last camp it is the overall time difference. */
export function deltaSummary(rows: SplitRow[]): string {
  let i = rows.length - 1;
  while (i >= 0 && rows[i].total_delta === null) i--;
  if (i < 0) return "";
  const label = i === rows.length - 1 ? "総合差" : `${CAMP_LABELS[rows[i].camp]}まで`;
  return `${label} ${delta(rows[i].total_delta)}`;
}

export function splitTable<R extends SplitRow>(rows: R[], options: SplitTableOptions<R> = {}): string {
  const extra = options.extra ?? [];
  const body = rows
    .map(
      (r) => `<tr${options.rowAttrs ? ` ${options.rowAttrs(r)}` : ""}>
        <td>${CAMP_LABELS[r.camp]}</td>
        <td>${r.kill === null ? "" : clock(r.kill)}</td>
        <td class="primary">${delta(r.total_delta)}</td>
        <td class="sub">${delta(r.segment_delta)}</td>
        <td class="sub">${refCell(r, r.travel_delta === null ? null : delta(r.travel_delta))}</td>
        <td class="sub">${refCell(r, r.fight_delta === null ? null : delta(r.fight_delta))}</td>
        <td class="sub">${duration(r.segment)}</td>
        <td class="sub">${duration(r.travel)}</td>
        <td class="sub">${duration(r.fight)}</td>
        <td class="sub">${refCell(r, r.hit_delta === null ? null : delta(r.hit_delta))}</td>
        <td class="sub">${duration(r.ref_segment)}</td>
        <td class="sub">${refCell(r, r.ref_travel === null ? null : `${duration(r.ref_travel)} / ${duration(r.ref_fight)}`)}</td>
        ${extra.map((c) => c.cell(r)).join("")}
      </tr>`,
    )
    .join("");
  return `<div class="table-scroll"><table>
    <thead><tr>
      <th>キャンプ</th>
      <th>撃破</th>
      <th class="primary" title="このキャンプを倒した時点で、お手本より何秒遅れているか（＋が遅れ）">累計差</th>
      <th title="この区間で累計差がいくら増えたか（＋なら遅れが広がった）">区間の増減</th>
      <th title="移動がお手本より何秒長いか。移動差 + 戦闘差 = 区間の増減">移動差</th>
      <th title="戦闘がお手本より何秒長いか。移動差 + 戦闘差 = 区間の増減">戦闘差</th>
      <th>区間</th>
      <th title="前の撃破（1 つ目はキャンプの出現）から、このキャンプで被弾し始めるまで（録画で殴り始めの印を打った試行は印まで）">移動</th>
      <th title="被弾し始めて（印があれば殴り始めて）から撃破まで。移動 + 戦闘 = 区間">戦闘</th>
      <th title="殴り始めた（印がなければ被弾し始めた）時点で、お手本の殴り始めより何秒遅れているか（＋が遅れ）">殴り始めの累計差</th>
      <th>お手本区間</th>
      <th title="お手本の移動 / 戦闘">お手本 移動/戦闘</th>
      ${extra.map((c) => c.head).join("")}
    </tr></thead>
    <tbody>${body}</tbody>
  </table></div>`;
}
