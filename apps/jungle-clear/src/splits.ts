// The split table, shared by the trial history and the recording review.
// Mirrors the Rust `SplitRow` in src-tauri/src/compare.rs.
export type Camp = "blue" | "gromp" | "wolves" | "raptors" | "red" | "krugs" | "scuttle";
export type Status = "in_progress" | "completed" | "aborted";
export type SplitRow = {
  camp: Camp;
  kill: number | null;
  segment: number | null;
  hit: number | null;
  start_marked: boolean;
  travel: number | null;
  fight: number | null;
  leave: number | null;
  overlap: number | null;
  actual_travel: number | null;
  ref_kill: number | null;
  ref_hit: number | null;
  ref_segment: number | null;
  ref_travel: number | null;
  ref_fight: number | null;
  segment_delta: number | null;
  total_delta: number | null;
  hit_delta: number | null;
  travel_delta: number | null;
  fight_delta: number | null;
};

// Mirrors the Rust `Loss` in src-tauri/src/compare.rs.
export type LossPart = "travel" | "fight" | "segment";
export type Loss = { index: number; part: LossPart; seconds: number; segment_delta: number };

/** What to look at when time went to each part. */
const CHECKS = {
  travel: "前のキャンプを離れるのが遅い／道すじ／着いてから殴り始めるまでの間／次のキャンプの湧き待ち",
  fight: "スキル順・使い忘れ／AA キャンセル・リセット／スマイトのタイミング／立ち位置・まとめ方／レベルやアイテムの違い",
  overlap: "0 に近いなら離れるのが遅い。大きいのに撃破が遅れたなら早く離れすぎ",
};
const NOISE_NOTE =
  "殴り始めは、印（A）がなければ被弾開始で代用しているので約 0.7 秒遅れる。0.5 秒以下の差は誤差として扱う。";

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

/** A cell from a leave-start mark: "データなし" for a killed camp without one. */
function markCell(row: SplitRow, value: number | null): string {
  if (row.kill === null) return "";
  return value === null ? NO_DATA : duration(value);
}

export type SplitTableOptions<R> = {
  /** HTML after the own fight start, e.g. the detected hit when a mark replaced it. */
  startNote?: (row: R) => string;
  /** Attributes (HTML) for each `<tr>` of the body, e.g. a class and data-*. */
  rowAttrs?: (row: R) => string;
  /** Where the most time was lost; its row is highlighted and named above the table. */
  loss?: Loss | null;
  /** HTML after the loss line, e.g. a button to watch that moment. */
  lossAction?: (loss: Loss, row: R) => string;
};

const PART_LABELS: Record<LossPart, string> = { travel: "移動", fight: "戦闘", segment: "区間" };

/** One line naming the segment that lost the most to the reference, and what to check there. */
function lossLine<R extends SplitRow>(rows: R[], options: SplitTableOptions<R>): string {
  const loss = options.loss;
  if (!loss) {
    return rows.some((r) => r.segment_delta !== null)
      ? `<p class="loss">お手本より 0.5 秒を超えて損した区間はない</p>`
      : "";
  }
  const row = rows[loss.index];
  const where = `<strong>${CAMP_LABELS[row.camp]}</strong>`;
  const action = options.lossAction?.(loss, row) ?? "";
  if (loss.part === "segment") {
    return `<p class="loss">一番損した区間: ${where} 区間で ${delta(loss.seconds)} 秒（移動/戦闘は分けられない。殴り始めの印 A を打つと分けられる）${action}</p>`;
  }
  const previous = loss.index > 0 ? rows[loss.index - 1] : null;
  const overlap =
    loss.part === "travel" && previous?.overlap != null
      ? `。前のキャンプの重なり ${duration(previous.overlap)}（${CHECKS.overlap}）`
      : "";
  return `<p class="loss">一番損した区間: ${where} ${PART_LABELS[loss.part]}で ${delta(loss.seconds)} 秒（区間 ${delta(loss.segment_delta)}）${action}</p>
    <p class="loss-check">確認: ${CHECKS[loss.part]}${overlap}</p>
    <p class="loss-check">※ ${NOISE_NOTE}</p>`;
}

/** The latest cumulative delta; at the route's last camp it is the overall time difference. */
export function deltaSummary(rows: SplitRow[]): string {
  let i = rows.length - 1;
  while (i >= 0 && rows[i].total_delta === null) i--;
  if (i < 0) return "";
  const label = i === rows.length - 1 ? "総合差" : `${CAMP_LABELS[rows[i].camp]}まで`;
  return `${label} ${delta(rows[i].total_delta)}`;
}

/** The own fight start, tagged with where it came from: the A mark or the first hit taken. */
function startCell(row: SplitRow): string {
  if (row.hit === null) return row.kill === null ? "" : NO_DATA;
  const source = row.start_marked
    ? `<span class="source" title="録画で打った殴り始めの印（A）">印</span>`
    : `<span class="source" title="体力が下がり始めた時刻。最初の攻撃より約 0.7 秒遅い">被弾</span>`;
  return `${clock(row.hit)} ${source}`;
}

// Facts on the left (own / reference / delta for each kind of time, in the
// order they happen at a camp), the derived segment split on the right.
export function splitTable<R extends SplitRow>(rows: R[], options: SplitTableOptions<R> = {}): string {
  const body = rows
    .map(
      (r, i) => `<tr${options.rowAttrs ? ` ${options.rowAttrs(r)}` : ""}${i === options.loss?.index ? " data-worst" : ""}>
        <td>${CAMP_LABELS[r.camp]}</td>
        <td class="group-start">${r.kill === null ? "" : clock(r.kill)}</td>
        <td class="sub">${r.ref_kill === null ? "" : clock(r.ref_kill)}</td>
        <td class="primary">${delta(r.total_delta)}</td>
        <td class="group-start">${startCell(r)}${options.startNote?.(r) ?? ""}</td>
        <td class="sub">${refCell(r, r.ref_hit === null ? null : clock(r.ref_hit))}</td>
        <td class="sub">${refCell(r, r.hit_delta === null ? null : delta(r.hit_delta))}</td>
        <td class="group-start sub">${r.kill === null ? "" : r.leave === null ? NO_DATA : clock(r.leave)}</td>
        <td class="group-start sub">${delta(r.segment_delta)}</td>
        <td class="sub">${refCell(r, r.travel_delta === null ? null : delta(r.travel_delta))}</td>
        <td class="sub">${refCell(r, r.fight_delta === null ? null : delta(r.fight_delta))}</td>
        <td class="sub">${duration(r.segment)}</td>
        <td class="sub">${duration(r.travel)}</td>
        <td class="sub">${duration(r.fight)}</td>
        <td class="sub">${duration(r.ref_segment)}</td>
        <td class="sub">${refCell(r, r.ref_travel === null ? null : `${duration(r.ref_travel)} / ${duration(r.ref_fight)}`)}</td>
        <td class="sub">${markCell(r, r.overlap)}</td>
        <td class="sub">${i === 0 ? "" : markCell(r, r.actual_travel)}</td>
      </tr>`,
    )
    .join("");
  return `${lossLine(rows, options)}<div class="table-scroll"><table>
    <thead><tr>
      <th rowspan="2">キャンプ</th>
      <th colspan="3" class="group group-start">撃破</th>
      <th colspan="3" class="group group-start">殴り始め</th>
      <th class="group group-start">離脱開始</th>
      <th colspan="10" class="group group-start" title="撃破と殴り始めから出した区間の内訳">解釈</th>
    </tr><tr>
      <th class="group-start">自分</th>
      <th>お手本</th>
      <th class="primary" title="このキャンプを倒した時点で、お手本より何秒遅れているか（＋が遅れ）">累計差</th>
      <th class="group-start" title="印（A）を打ったキャンプは印、ほかは被弾開始（体力が下がり始めた時刻）">自分</th>
      <th title="お手本がこのキャンプを殴り始めた時刻（試行の開始から）">お手本</th>
      <th title="殴り始めた（印がなければ被弾し始めた）時点で、お手本の殴り始めより何秒遅れているか（＋が遅れ）">累計差</th>
      <th class="group-start" title="印（D）で打った、このキャンプを離れて次へ向かい始めた時刻。お手本にはない">自分</th>
      <th class="group-start" title="この区間で累計差がいくら増えたか（＋なら遅れが広がった）。移動差 + 戦闘差 = 区間の増減">区間の増減</th>
      <th title="移動がお手本より何秒長いか">移動差</th>
      <th title="戦闘がお手本より何秒長いか">戦闘差</th>
      <th>区間</th>
      <th title="前の撃破（1 つ目はキャンプの出現）から、このキャンプを殴り始めるまで。確認: ${CHECKS.travel}">移動</th>
      <th title="殴り始めてから撃破まで。移動 + 戦闘 = 区間。確認: ${CHECKS.fight}">戦闘</th>
      <th>お手本区間</th>
      <th title="お手本の移動 / 戦闘">お手本 移動/戦闘</th>
      <th title="このキャンプが倒れる前に次へ向かい始めた時間（撃破 − 離脱開始の印 D）。区間には足し込まない。${CHECKS.overlap}">重なり</th>
      <th title="前のキャンプを離れ始めて（印 D）から、このキャンプを殴り始めるまで。ふつうは前の重なり + 移動">実際の移動</th>
    </tr></thead>
    <tbody>${body}</tbody>
  </table></div>`;
}
