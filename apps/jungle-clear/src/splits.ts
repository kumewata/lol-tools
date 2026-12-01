// The split table, shared by the trial history and the recording review.
import { lossSecond, rowSeconds } from "./refvideo.ts";

// Mirrors the Rust `SplitRow` in src-tauri/src/compare.rs.
export type Camp = "blue" | "gromp" | "wolves" | "raptors" | "red" | "krugs" | "scuttle";
export type Status = "in_progress" | "completed" | "aborted";
export type StartSource = "mark" | "hit" | "manual";
export type SplitRow = {
  camp: Camp;
  kill: number | null;
  segment: number | null;
  hit: number | null;
  start_source: StartSource | null;
  travel: number | null;
  fight: number | null;
  leave: number | null;
  overlap: number | null;
  actual_travel: number | null;
  ref_kill: number | null;
  ref_hit: number | null;
  ref_start_source: StartSource | null;
  ref_segment: number | null;
  ref_travel: number | null;
  ref_fight: number | null;
  segment_delta: number | null;
  total_delta: number | null;
  hit_delta: number | null;
  travel_delta: number | null;
  fight_delta: number | null;
};

/**
 * The rows of a route before a trial starts: no own values or deltas, but the
 * selected reference's kills and fight starts, so the target is in view while
 * waiting (inventory #10). Derived values (segments, travel, fight) are left
 * to the backend once a trial exists.
 */
export function routeRows(
  camps: Camp[],
  reference: {
    kills: number[];
    fight_starts: (number | null)[];
    /** Missing for references saved before the source was kept. */
    fight_start_sources?: (StartSource | null)[];
  } | null,
): SplitRow[] {
  return camps.map((camp, i) => ({
    camp,
    kill: null,
    segment: null,
    hit: null,
    start_source: null,
    travel: null,
    fight: null,
    leave: null,
    overlap: null,
    actual_travel: null,
    ref_kill: reference?.kills[i] ?? null,
    ref_hit: reference?.fight_starts[i] ?? null,
    ref_start_source: reference?.fight_start_sources?.[i] ?? null,
    ref_segment: null,
    ref_travel: null,
    ref_fight: null,
    segment_delta: null,
    total_delta: null,
    hit_delta: null,
    travel_delta: null,
    fight_delta: null,
  }));
}

// Mirrors the Rust `Loss` and `Breakdown` in src-tauri/src/compare.rs.
export type LossPart = "travel" | "fight" | "segment";
export type Loss = { index: number; part: LossPart; seconds: number; segment_delta: number };
export type Breakdown = { total: number; travel: number; fight: number; unsplit: number };

/** Deltas this small are noise. Mirrors `NOISE` in src-tauri/src/compare.rs. */
export const NOISE = 0.5;

/** What to look at when time went to each part. */
const CHECKS = {
  travel: "前のキャンプを離れるのが遅い／道すじ／着いてから殴り始めるまでの間／次のキャンプの湧き待ち",
  fight: "スキル順・使い忘れ／AA キャンセル・リセット／スマイトのタイミング／立ち位置・まとめ方／レベルやアイテムの違い",
};
const LEGEND =
  "赤はお手本より遅い、緑は速い差で、0.5 秒以下は誤差として灰色。殴り始めは、印（A）がなければ被弾開始で代用するので約 0.7 秒遅れる。";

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

/** One finished trial in the review picker. Mirrors `TrialSummary` in src-tauri/src/review.rs. */
export type TrialSummary = {
  id: number;
  route_name: string;
  status: Status;
  kills: number;
  camps: number;
  last_kill: number | null;
  started_at_ms: number | null;
};

/** The picker's line for a trial, with the last kill written as in the trial history. */
export function trialSummaryLabel(t: TrialSummary): string {
  return [
    dateTime(t.started_at_ms),
    t.route_name,
    STATUS_LABELS[t.status],
    `${t.kills}/${t.camps}`,
    `最終撃破 ${clock(t.last_kill)}`,
  ].join(" ・ ");
}

/** Seconds in a sentence: "12.3 秒" (DESIGN.md「時刻と数字の書き方」). */
export function duration(seconds: number | null): string {
  return seconds === null ? "" : `${seconds.toFixed(1)} 秒`;
}

/** Seconds in a table cell: the unit is in the column head. */
export function cellSeconds(seconds: number | null): string {
  return seconds === null ? "" : seconds.toFixed(1);
}

/**
 * A difference to one decimal, always signed: "+1.2", "−0.4" (U+2212), and
 * "0.0" without a sign once it rounds to zero.
 */
export function signed(seconds: number): string {
  const tenths = Math.round(seconds * 10);
  const sign = tenths > 0 ? "+" : tenths < 0 ? "−" : "";
  return `${sign}${(Math.abs(tenths) / 10).toFixed(1)}`;
}

/**
 * A number tile (DESIGN.md「数字のまとめ（タイル）」): the label above, the
 * number, then what it is compared with, each with its sign.
 */
export function tile(label: string, value: string, subs: string[] = []): string {
  return `<div class="tile"><span class="tile-label">${label}</span><strong>${value}</strong>${subs
    .map((s) => `<span class="tile-sub">${s}</span>`)
    .join("")}</div>`;
}

export function tileRow(tiles: string[]): string {
  return `<div class="tiles">${tiles.join("")}</div>`;
}

export function delta(seconds: number | null): string {
  if (seconds === null) return "";
  const cls = seconds > NOISE ? "slower" : seconds < -NOISE ? "faster" : "even";
  return `<span class="${cls}">${signed(seconds)}</span>`;
}

export function escapeHtml(text: string): string {
  const el = document.createElement("span");
  el.textContent = text;
  return el.innerHTML;
}

/** Why a cell that could hold a value is empty. */
type Gap = "own_start" | "ref_start" | "leave" | "previous_leave" | "first";
const GAP_TITLES: Record<Gap, string> = {
  own_start: "自分の殴り始めがない（被弾を検知できなかった）。録画で A を打つと出る",
  ref_start: "お手本にこのキャンプの殴り始めがない。お手本の一覧の「直す」で入れると出る",
  leave: "離脱開始の印がない。録画で D を打つと出る",
  previous_leave: "前のキャンプに離脱開始の印がない。録画で D を打つと出る",
  first: "1 つ目のキャンプには前のキャンプがない",
};

/** `value`, or a dash saying why it is missing; empty when nothing explains it (not reached yet). */
function cell(value: string | null, reasons: (Gap | false)[]): string {
  if (value !== null) return value;
  const why = reasons.filter((r): r is Gap => r !== false);
  return why.length ? `<span class="gap" title="${why.map((r) => GAP_TITLES[r]).join("。")}">—</span>` : "";
}

const SOURCE_TAGS: Record<StartSource, [string, string]> = {
  mark: ["印", "録画で打った殴り始めの印（A）"],
  hit: ["被弾", "体力が下がり始めた時刻。最初の攻撃より約 0.7 秒遅い"],
  manual: ["手入力", "お手本の入力で入れた時刻"],
};

function sourceTag(source: StartSource | null): string {
  if (source === null) return "";
  const [label, title] = SOURCE_TAGS[source];
  return ` <span class="source" title="${title}">${label}</span>`;
}

/** One side's start is the first hit and the other's is not: travel and fight are off by about 0.7 s. */
function sourcesDiffer(row: SplitRow): boolean {
  return row.start_source !== null && row.ref_start_source !== null && (row.start_source === "hit") !== (row.ref_start_source === "hit");
}

const DIFFERENT_SOURCES = `<span class="source" title="自分とお手本で殴り始めの由来が違う（被弾は約 0.7 秒遅い）。この差はその分ずれる">?</span>`;

export type SplitTableOptions<R> = {
  /** HTML after the own fight start, e.g. the detected hit when a mark replaced it. */
  startNote?: (row: R) => string;
  /** Attributes (HTML) for each `<tr>` of the body, e.g. a class and data-*. */
  rowAttrs?: (row: R) => string;
  /** Where the most time was lost; its row is highlighted and named above the table. */
  loss?: Loss | null;
  /** The overall delta split into travel and fight, shown before the loss. */
  breakdown?: Breakdown | null;
  /** HTML after the loss line, e.g. a button to watch that moment. */
  lossAction?: (loss: Loss, row: R) => string;
  /** The reference's video offset: its kill and fight start link to that moment of its video. */
  refVideo?: { offset: number } | null;
  /**
   * Attributes (HTML) that make an own time play the own recording, or null
   * to leave it plain (no recording, or no video second for it).
   */
  ownVideo?: (row: R, index: number, moment: OwnMoment) => string | null;
};

/** The own times that link to the own recording. */
export type OwnMoment = "kill" | "start" | "leave";
/** How far before each moment the own recording plays, as `LEAD_BEFORE_*` in src-tauri/src/review.rs. */
export const OWN_LEAD: Record<OwnMoment, number> = { kill: 5, start: 1, leave: 2 };
const OWN_MOMENT_LABELS: Record<OwnMoment, string> = { kill: "撃破", start: "殴り始め", leave: "離脱開始" };

/** The video seconds of a review row that its own time `moment` plays from (src/review.ts). */
export type OwnSeeks = { kill_seek: number | null; fight_seek: number | null; leave_seek: number | null };
export function ownSeek(row: OwnSeeks, moment: OwnMoment): number | null {
  return { kill: row.kill_seek, start: row.fight_seek, leave: row.leave_seek }[moment];
}

/** An own time that plays the own recording a little before it; plain text without `attrs`. */
export function ownVideoLink(text: string, attrs: string | null, moment: OwnMoment): string {
  if (attrs === null) return text;
  const title = `自分の録画を${OWN_MOMENT_LABELS[moment]}の ${OWN_LEAD[moment]} 秒前から見る`;
  return `<button type="button" class="link own-time" ${attrs} title="${title}">${text}</button>`;
}

/** A reference time that plays its video from `seconds` (src/refplayer.ts handles the click). */
function refVideoLink(text: string, seconds: number | null, what: string): string {
  if (seconds === null) return text;
  return `<button type="button" class="link ref-time" data-ref-video="${seconds}" title="お手本の動画を${what}から見る">${text}</button>`;
}

const PART_LABELS: Record<LossPart, string> = { travel: "移動", fight: "戦闘", segment: "区間" };

/** The latest cumulative delta and what it is up to: the route's end ("総合差") or a camp. */
function latestDelta(rows: SplitRow[]): { label: string; seconds: number } | null {
  let i = rows.length - 1;
  while (i >= 0 && rows[i].total_delta === null) i--;
  if (i < 0) return null;
  return { label: i === rows.length - 1 ? "総合差" : `${CAMP_LABELS[rows[i].camp]}まで`, seconds: rows[i].total_delta! };
}

/** The latest cumulative delta; at the route's last camp it is the overall time difference. */
export function deltaSummary(rows: SplitRow[]): string {
  const latest = latestDelta(rows);
  return latest ? `${latest.label} ${delta(latest.seconds)}` : "";
}

/**
 * "総合差の内訳: 移動 −0.4 / 戦闘 +7.5": where the delta went, before naming one
 * segment. The heading above (the trial's title or summary) already shows the
 * delta itself, so it is not repeated here.
 */
export function breakdownLine(rows: SplitRow[], b: Breakdown | null | undefined): string {
  const latest = latestDelta(rows);
  if (!b || !latest) return "";
  const head = `${latest.label}の内訳:`;
  if (!rows.some((r) => r.travel_delta !== null)) {
    return `<p class="breakdown">${head} 殴り始めがないので、移動と戦闘には分けられない</p>`;
  }
  const parts = [`移動 ${delta(b.travel)}`, `戦闘 ${delta(b.fight)}`];
  if (Math.abs(b.unsplit) >= 0.05) parts.push(`分けられない区間 ${delta(b.unsplit)}`);
  return `<p class="breakdown">${head} ${parts.join(" / ")}</p>`;
}

/** Why the worst segment cannot be split, and what would split it. */
function unsplitReason(row: SplitRow): string {
  const why = [];
  if (row.hit === null) why.push("自分の殴り始めがない。録画で印 A を打つと分けられる");
  if (row.ref_hit === null) why.push("お手本にこのキャンプの殴り始めがない。お手本の一覧の「直す」で殴り始めを入れると分けられる");
  return `移動/戦闘は分けられない（${why.join("。")}）`;
}

/** The one thing to check first in the worst segment, from what the table knows about it. */
export function nextCheck(rows: SplitRow[], loss: Loss): string {
  const row = rows[loss.index];
  const here = CAMP_LABELS[row.camp];
  if (loss.part === "segment") return "";
  if (row.start_source === "hit" && sourcesDiffer(row)) {
    // No space between a camp name and its particle (Japanese next to Japanese).
    return `${here}の殴り始めは被弾で推定（約 0.7 秒遅い）なので、録画で A を打って確かめる`;
  }
  if (loss.part === "fight") return `殴り始めの 1 秒前から見て、スキル順・使い忘れと AA キャンセルを確かめる`;
  const previous = loss.index > 0 ? rows[loss.index - 1] : null;
  if (!previous) return `開始から${here}を殴り始めるまでの道すじと湧き待ちを見る`;
  const from = CAMP_LABELS[previous.camp];
  if (previous.overlap === null) return `${from}の離脱開始（D）を打つと、離れるのが遅いのか道すじなのかが分かる`;
  if (previous.overlap <= NOISE) {
    return `${from}を倒しきる前に${here}へ歩き出す（重なり ${duration(previous.overlap)}）`;
  }
  return `${from}は早めに離れている（重なり ${duration(previous.overlap)}）。道すじと、着いてから殴り始めるまでの間を見る`;
}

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
  const refAt = options.refVideo ? lossSecond(loss, row, options.refVideo.offset) : null;
  const refAction =
    refAt === null
      ? ""
      : ` <button type="button" class="link" data-ref-video="${refAt}">お手本の動画で見る</button>`;
  const action = (options.lossAction?.(loss, row) ?? "") + refAction;
  if (loss.part === "segment") {
    // A delta has no unit (DESIGN.md「時刻と数字の書き方」), as in （区間 +1.2）.
    return `<p class="loss">一番損した区間: ${where} 区間で ${delta(loss.seconds)}（${unsplitReason(row)}）${action}</p>`;
  }
  const other = loss.part === "travel" ? row.fight_delta : row.travel_delta;
  const what =
    other !== null && Math.abs(other - loss.seconds) < 0.05
      ? `移動と戦闘で 各 ${delta(loss.seconds)}`
      : `${PART_LABELS[loss.part]}で ${delta(loss.seconds)}`;
  return `<p class="loss">一番損した区間: ${where} ${what}（区間 ${delta(loss.segment_delta)}）${action}</p>
    <p class="loss-check">次: ${nextCheck(rows, loss)}</p>
    <details class="loss-check"><summary>ほかの候補</summary>${CHECKS[loss.part]}</details>`;
}

/** The own fight start, tagged with where it came from: the A mark or the first hit taken. */
function startCell(row: SplitRow, link: (text: string) => string): string {
  if (row.kill === null) return "";
  return cell(row.hit === null ? null : `${link(clock(row.hit))}${sourceTag(row.start_source)}`, ["own_start"]);
}

/** Show or hide the breakdown columns of every split table; the choice outlives re-renders. */
export function installDetailToggle() {
  const KEY = "split-detail";
  try {
    document.body.classList.toggle("show-detail", localStorage.getItem(KEY) === "1");
  } catch {}
  document.addEventListener("click", (e) => {
    if (!(e.target as HTMLElement).closest("[data-toggle-detail]")) return;
    const shown = document.body.classList.toggle("show-detail");
    try {
      localStorage.setItem(KEY, shown ? "1" : "0");
    } catch {}
  });
}

// Facts on the left (own / reference / delta for each kind of time, in the
// order they happen at a camp), then the derived deltas, then the seconds
// they come from (folded by default).
export function splitTable<R extends SplitRow>(rows: R[], options: SplitTableOptions<R> = {}): string {
  // Without any fight start in the reference, its columns say so once above the table.
  const hasRef = rows.some((r) => r.ref_kill !== null);
  const refStarts = rows.some((r) => r.ref_hit !== null);
  const body = rows
    .map((r, i) => {
      const reached = r.kill !== null;
      const ref = r.ref_kill !== null;
      const ownGap = r.hit === null && "own_start";
      const refGap = r.ref_hit === null && "ref_start";
      // A delta that needs both fight starts: blank until reached, or when the reference has none at all.
      const startDelta = (value: number | null, mark = "") =>
        reached && ref && refStarts ? cell(value === null ? null : `${delta(value)}${mark}`, [ownGap, refGap]) : "";
      const differ = sourcesDiffer(r) ? DIFFERENT_SOURCES : "";
      const ownPart = (value: number | null) => (reached ? cell(value === null ? null : cellSeconds(value), [ownGap]) : "");
      const refPart = (value: number | null) =>
        ref && refStarts ? cell(value === null ? null : cellSeconds(value), [refGap]) : "";
      const previous = i > 0 ? rows[i - 1] : null;
      const at = options.refVideo ? rowSeconds(r, options.refVideo.offset) : { kill: null, start: null };
      const refKill = ref ? refVideoLink(clock(r.ref_kill), at.kill, "撃破の 5 秒前") : "";
      const refStart =
        r.ref_hit === null ? null : `${refVideoLink(clock(r.ref_hit), at.start, "殴り始めの 1 秒前")}${sourceTag(r.ref_start_source)}`;
      const own = (text: string, moment: OwnMoment) => ownVideoLink(text, options.ownVideo?.(r, i, moment) ?? null, moment);
      const actual = !reached
        ? ""
        : previous
          ? cell(r.actual_travel === null ? null : cellSeconds(r.actual_travel), [previous.leave === null && "previous_leave", ownGap])
          : cell(null, ["first"]);
      return `<tr${options.rowAttrs ? ` ${options.rowAttrs(r)}` : ""}${i === options.loss?.index ? " data-worst" : ""}>
        <td class="camp">${CAMP_LABELS[r.camp]}</td>
        <td class="group-start">${reached ? own(clock(r.kill), "kill") : ""}</td>
        <td class="sub">${refKill}</td>
        <td class="primary">${delta(r.total_delta)}</td>
        <td class="group-start">${startCell(r, (text) => own(text, "start"))}${options.startNote?.(r) ?? ""}</td>
        <td class="sub">${ref && refStarts ? cell(refStart, [refGap]) : ""}</td>
        <td class="sub">${startDelta(r.hit_delta)}</td>
        <td class="group-start sub">${reached ? cell(r.leave === null ? null : own(clock(r.leave), "leave"), ["leave"]) : ""}</td>
        <td class="group-start">${delta(r.segment_delta)}</td>
        <td>${startDelta(r.travel_delta, differ)}</td>
        <td>${startDelta(r.fight_delta, differ)}</td>
        <td class="detail group-start sub">${cellSeconds(r.segment)}</td>
        <td class="detail sub">${ownPart(r.travel)}</td>
        <td class="detail sub">${ownPart(r.fight)}</td>
        <td class="detail sub">${cellSeconds(r.ref_segment)}</td>
        <td class="detail sub">${refPart(r.ref_travel)}</td>
        <td class="detail sub">${refPart(r.ref_fight)}</td>
        <td class="detail sub">${reached ? cell(r.overlap === null ? null : cellSeconds(r.overlap), ["leave"]) : ""}</td>
        <td class="detail sub">${actual}</td>
      </tr>`;
    })
    .join("");
  const noRefStarts =
    hasRef && !refStarts
      ? `<p class="hint">お手本に殴り始めがないので、殴り始めの累計差と移動差・戦闘差は出ない（お手本の一覧の「直す」で殴り始めを入れると出る）</p>`
      : "";
  return `${breakdownLine(rows, options.breakdown)}${lossLine(rows, options)}${noRefStarts}<div class="table-scroll"><table>
    <thead><tr>
      <th rowspan="2" class="camp">キャンプ</th>
      <th colspan="3" class="group group-start">撃破</th>
      <th colspan="3" class="group group-start">殴り始め</th>
      <th class="group group-start">離脱開始</th>
      <th colspan="3" class="group group-start" title="撃破と殴り始めから出した、区間ごとの差">解釈 <button type="button" class="link" data-toggle-detail title="差のもとになった秒数（区間・移動・戦闘・重なりなど）"><span class="when-folded">内訳を出す</span><span class="when-open">内訳を隠す</span></button></th>
      <th colspan="8" class="detail group group-start" title="差のもとになった秒数">内訳（秒）</th>
    </tr><tr>
      <th class="group-start">自分</th>
      <th>お手本</th>
      <th class="primary" title="このキャンプを倒した時点で、お手本より何秒遅れているか（＋が遅れ）">累計差</th>
      <th class="group-start" title="印（A）を打ったキャンプは印、ほかは被弾開始（体力が下がり始めた時刻）">自分</th>
      <th title="お手本がこのキャンプを殴り始めた時刻（試行の開始から）。印・被弾・手入力は由来">お手本</th>
      <th title="殴り始めた（印がなければ被弾し始めた）時点で、お手本の殴り始めより何秒遅れているか（＋が遅れ）">累計差</th>
      <th class="group-start" title="印（D）で打った、このキャンプを離れて次へ向かい始めた時刻。お手本にはない">自分</th>
      <th class="group-start" title="この区間で累計差がいくら増えたか（＋なら遅れが広がった）。移動差 + 戦闘差 = 区間の増減">区間の増減</th>
      <th title="移動がお手本より何秒長いか。? は自分とお手本で殴り始めの由来が違う">移動差</th>
      <th title="戦闘がお手本より何秒長いか。? は自分とお手本で殴り始めの由来が違う">戦闘差</th>
      <th class="detail group-start">区間</th>
      <th class="detail" title="前の撃破（1 つ目はキャンプの出現）から、このキャンプを殴り始めるまで">移動</th>
      <th class="detail" title="殴り始めてから撃破まで。移動 + 戦闘 = 区間">戦闘</th>
      <th class="detail">お手本区間</th>
      <th class="detail">お手本移動</th>
      <th class="detail">お手本戦闘</th>
      <th class="detail" title="このキャンプが倒れる前に次へ向かい始めた時間（撃破 − 離脱開始の印 D）。区間には足し込まない。0 に近いなら離れるのが遅い">重なり</th>
      <th class="detail" title="前のキャンプを離れ始めて（印 D）から、このキャンプを殴り始めるまで。ふつうは前の重なり + 移動">実際の移動</th>
    </tr></thead>
    <tbody>${body}</tbody>
  </table></div>${hasRef ? `<p class="legend">※ ${LEGEND}</p>` : ""}`;
}
