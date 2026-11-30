import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import {
  type Breakdown,
  type Loss,
  type SplitRow,
  type TrialSummary,
  CAMP_LABELS,
  type Camp,
  type OwnMoment,
  clock as fullClock,
  dateTime,
  hourMinute,
  escapeHtml,
  ownSeek,
  splitTable,
  trialSummaryLabel,
} from "./splits";
import { layoutVideos, refVideoOption } from "./refplayer";
import { type ReviewRequest, refreshRecorded } from "./ownvideo";

// Reviewing a trial on its recording. Mirrors src-tauri/src/review.rs.
type MarkKind = "attack_start" | "leave_start";
// The trial history's split row plus what the recording adds.
type ReviewRow = SplitRow & {
  seek: number | null;
  travel_seek: number | null;
  fight_seek: number | null;
  detected_hit: number | null;
  kill_video: number | null;
  attack_start_video: number | null;
  kill_seek: number | null;
  leave_seek: number | null;
};
// Video seconds. `end` is null when the trial's end is not in the recording.
type TrialSpan = { seek: number; start: number; end: number | null };
// Wall-clock ms. An estimated start lies between `from_ms` and `to_ms`.
type TrialTime = { from_ms: number; to_ms: number | null; estimated: boolean; length_s: number | null };
type RecordingTimes = { id: string; started_at_ms: number; ended_at_ms: number };
type ReviewView = {
  trial_id: number;
  recording: { id: string; video_path: string; started_at_ms: number } | null;
  rows: ReviewRow[];
  loss: Loss | null;
  breakdown: Breakdown | null;
  span: TrialSpan | null;
  reference_name: string | null;
  recordings_dir: string | null;
  trial_time: TrialTime | null;
  nearby: { before: RecordingTimes | null; after: RecordingTimes | null } | null;
};

// What `review_set_mark` adds: the camp the mark went to and its in-game time.
type MarkedView = ReviewView & { marked: { camp: Camp; at: number } };
const MARK_LABELS: Record<MarkKind, string> = { attack_start: "殴り始め", leave_start: "離脱開始" };

const KEYS: Record<string, MarkKind> = { a: "attack_start", d: "leave_start" };
const SEEK_STEP = 2;

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

function clock(seconds: number | null): string {
  return seconds === null ? "" : fullClock(seconds);
}

// With a mark in the fight-start cell, the detected hit it replaced.
function startNote(r: ReviewRow): string {
  return r.start_source === "mark" && r.detected_hit !== null
    ? ` <span class="source" title="体力が下がり始めた時刻（自動検知）">被弾 ${clock(r.detected_hit)}</span>`
    : "";
}

function rowAttrs(r: ReviewRow): string {
  const index = `data-index="${view?.rows.indexOf(r) ?? -1}"`;
  return r.seek === null
    ? index
    : `${index} class="seekable" data-seek="${r.seek}" title="被弾開始（印があれば殴り始め）の少し前か、撃破の 5 秒前から再生"`;
}

// An own time in the table plays the recording a little before it, like a row.
function ownVideo(r: ReviewRow, _index: number, moment: OwnMoment): string | null {
  const at = ownSeek(r, moment);
  return at === null ? null : `data-seek="${at}"`;
}

// The row whose segment holds video second `t`: after the previous kill (the
// trial's start for the first camp), up to the camp's kill. Null outside.
function segmentAt(v: ReviewView, t: number): number | null {
  if (!v.span) return null;
  let from = v.span.start;
  for (const [i, r] of v.rows.entries()) {
    if (r.kill_video === null) return null;
    if (t > from && t <= r.kill_video) return i;
    from = r.kill_video;
  }
  return null;
}

// Where `A` would mark in segment `seg` at `t`, as `Trial::set_mark` decides:
// the next camp when this one already has an earlier attack start.
function attackTarget(v: ReviewView, seg: number, t: number): number {
  const earlier = v.rows[seg].attack_start_video;
  return earlier !== null && earlier < t && seg + 1 < v.rows.length ? seg + 1 : seg;
}

// Highlights the segment's row under the playback, and right under the video
// lists the keys with the camp each mark would go to.
function renderPlayhead() {
  const t = $<HTMLVideoElement>("review-video").currentTime;
  const seg = view?.recording ? segmentAt(view, t) : null;
  const target = view && seg !== null ? attackTarget(view, seg, t) : null;
  for (const tr of $("review-rows").querySelectorAll<HTMLElement>("tr[data-index]")) {
    const i = Number(tr.dataset.index);
    tr.classList.toggle("now", i === seg);
    tr.classList.toggle("a-target", i === target && i !== seg);
  }
  const keys = $("review-keys");
  keys.hidden = !view?.recording;
  if (!view?.recording) return;
  const name = (i: number) => `<strong>${CAMP_LABELS[view!.rows[i].camp]}</strong>`;
  const items =
    seg === null || target === null
      ? ["区間の外（印は付かない）", "<kbd>A</kbd> 殴り始め", "<kbd>D</kbd> 離脱開始"]
      : [
          `いまは ${name(seg)} の区間`,
          target === seg
            ? `<kbd>A</kbd> 殴り始め → ${name(seg)}`
            : `<kbd>A</kbd> 殴り始め → ${name(target)}（${CAMP_LABELS[view.rows[seg].camp]} は印があるので次へ）`,
          // With A already going to the next camp, Shift+A says nothing new.
          ...(target === seg && seg + 1 < view.rows.length ? [`<kbd>Shift</kbd>+<kbd>A</kbd> → ${name(seg + 1)}`] : []),
          `<kbd>D</kbd> 離脱開始 → ${name(seg)}`,
        ];
  items.push("<kbd>Z</kbd> 取り消し", "<kbd>←</kbd><kbd>→</kbd> 2 秒", "<kbd>Space</kbd> 再生/停止");
  const html = items.join(" ・ ");
  if (keys.innerHTML !== html) keys.innerHTML = html;
}

// A button that plays the moment the time was lost: the walk from a little
// before the previous kill, or the fight from a little before it starts.
function lossAction(loss: Loss, r: ReviewRow): string {
  const at = { travel: r.travel_seek, fight: r.fight_seek, segment: r.seek }[loss.part];
  const what = { travel: "前の撃破の 2 秒前から", fight: "殴り始めの 1 秒前から", segment: "このキャンプを" }[loss.part];
  return at === null ? "" : ` <button type="button" class="link" data-seek="${at}">${what}見る</button>`;
}

function recordingRange(r: RecordingTimes | null): string {
  return r ? `${dateTime(r.started_at_ms)}〜${hourMinute(r.ended_at_ms)}（${r.id}）` : "なし";
}

// Explains a missing recording: when the trial was and which recordings are around it.
function nearbyText(v: ReviewView): string[] {
  const t = v.trial_time;
  if (!t || !v.nearby) return [];
  const length = t.length_s === null ? "" : `（最終撃破まで ${clock(t.length_s)}）`;
  const when = t.estimated
    ? `日時不明（開始時刻を保存する前の試行）。${dateTime(t.from_ms)} より後${
        t.to_ms === null ? "" : `、${dateTime(t.to_ms)} より前`
      }に始まったはず（起動時刻と前後の試行から推定）${length}`
    : `${dateTime(t.from_ms)} ごろ開始${length}`;
  const { before, after } = v.nearby;
  // The latest the trial can have started. An estimate's `to_ms` is a later
  // trial's start, so this trial had ended by then. Null when nothing bounds it.
  const latestStart = t.estimated
    ? t.to_ms === null
      ? null
      : t.to_ms - (t.length_s ?? 0) * 1000
    : t.from_ms;
  const gapFrom = before ? dateTime(before.ended_at_ms) : "それより前";
  const gapTo = after ? dateTime(after.started_at_ms) : "いま";
  // Why there can be no recording: recording was off or failed, it was
  // deleted over the size limit, or the trial is older than own recording.
  const why = "（録画を切っていた、録画できなかった、容量の上限で消した、自前の録画を入れる前の試行のどれか）";
  let verdict: string;
  if (before && before.ended_at_ms > t.from_ms) {
    // Trials are linked to the recording running when they start.
    verdict = "直前の録画はこの時刻にも続いているが、この試行は録画に結び付いていない（自前の録画を入れる前の試行）。";
  } else if (latestStart !== null && (!after || after.started_at_ms > latestStart)) {
    verdict = `${gapFrom}〜${gapTo} は録画がなく、この試行はその間に始まっている${why}。`;
  } else {
    verdict = `${gapFrom}〜${gapTo} は録画がない。この試行がその間なら録画はない${why}。`;
  }
  return [
    `この試行: ${when}`,
    `直前の録画: ${recordingRange(before)}`,
    `直後の録画: ${recordingRange(after)}`,
    verdict,
  ];
}

let view: ReviewView | null = null;
let loadedVideo: string | null = null;
// Where to seek once the newly loaded video can seek.
let pendingSeek: number | null = null;
// Whether to play from `pendingSeek` once it is reached.
let pendingPlay = false;

function showError(err: unknown) {
  $("review-error").textContent = err ? String(err) : "";
  $("review-error").hidden = !err;
  if (err) showNote(null);
}

function showNote(text: string | null) {
  $("review-note").textContent = text ?? "";
  $("review-note").hidden = !text;
}

function render(v: ReviewView) {
  view = v;
  const video = $<HTMLVideoElement>("review-video");
  if (v.recording) {
    if (loadedVideo !== v.recording.video_path) {
      loadedVideo = v.recording.video_path;
      video.src = convertFileSrc(v.recording.video_path);
    }
    const started = new Date(v.recording.started_at_ms).toLocaleString();
    $("review-info").textContent = `録画 ${v.recording.id}（${started} 開始）`;
  } else {
    loadedVideo = null;
    video.removeAttribute("src");
    video.load();
    $("review-info").textContent = `この試行の録画が見つからない（探した場所: ${v.recordings_dir ?? "ビデオフォルダが分からない"}）`;
  }
  const nearby = v.recording ? [] : nearbyText(v);
  $("review-nearby").innerHTML = nearby.map((line) => `<li>${escapeHtml(line)}</li>`).join("");
  $("review-nearby").hidden = !nearby.length;
  video.hidden = !v.recording;
  layoutVideos();
  const summary = v.reference_name === null ? "お手本なし" : `お手本「${escapeHtml(v.reference_name)}」と比べる`;
  $("review-rows").innerHTML =
    `<p class="hint">${summary}</p>` + splitTable(v.rows, {
      startNote,
      rowAttrs,
      loss: v.loss,
      breakdown: v.breakdown,
      lossAction: v.recording ? lossAction : undefined,
      refVideo: refVideoOption(),
      ownVideo: v.recording ? ownVideo : undefined,
    });
  renderSpan();
}

// Shows where the trial lies on the video and whether playback is inside it.
function renderSpan() {
  const video = $<HTMLVideoElement>("review-video");
  const span = view?.recording ? view.span : null;
  $("review-span").hidden = !span;
  renderPlayhead();
  if (!span) return;
  const duration = Number.isFinite(video.duration) ? video.duration : null;
  const end = span.end ?? duration;
  const range = $("review-span-range");
  const head = $("review-span-head");
  range.hidden = head.hidden = !duration;
  if (duration) {
    const pct = (s: number) => `${Math.min(100, Math.max(0, (s / duration) * 100))}%`;
    range.style.left = pct(span.start);
    range.style.width = `calc(${pct(end ?? duration)} - ${pct(span.start)})`;
    head.style.left = pct(video.currentTime);
  }
  const now = video.currentTime;
  // The lead-in before the start, where choosing the trial seeks to, counts as inside.
  const outside = now < span.seek - 0.05 || (end !== null && now > end);
  const label = `この試行は映像の ${clock(span.start)}〜${span.end === null ? "（終わりは録画外）" : clock(span.end)}`;
  $("review-span-text").textContent = outside ? `${label} ・ いまは範囲外（${clock(now)}）` : label;
  $("review-span").classList.toggle("outside", outside);
}

// Seeks to `seconds` and stays paused, waiting for the video to load if needed.
function showAt(seconds: number) {
  const video = $<HTMLVideoElement>("review-video");
  video.pause();
  pendingPlay = false;
  if (video.readyState >= HTMLMediaElement.HAVE_METADATA) {
    pendingSeek = null;
    video.currentTime = seconds;
  } else {
    pendingSeek = seconds;
  }
}

async function open(trialId: number, rescan = false, toStart = false) {
  try {
    render(await invoke<ReviewView>("review_open", { trialId, rescan }));
    showNote(null);
    if (toStart && view?.recording && view.span) showAt(view.span.seek);
    showError(null);
  } catch (err) {
    showError(err);
  }
}

/** Lists the trials to review. Returns their ids, or null when they could not be read. */
async function loadTrials(): Promise<Set<number> | null> {
  try {
    const trials = await invoke<TrialSummary[]>("review_trials");
    const select = $<HTMLSelectElement>("review-trial");
    const selected = select.value;
    select.innerHTML =
      `<option value="">試行を選ぶ</option>` +
      trials
        .map((t) => `<option value="${t.id}">${trialSummaryLabel(t)}</option>`)
        .join("");
    select.value = trials.some((t) => String(t.id) === selected) ? selected : "";
    return new Set(trials.map((t) => t.id));
  } catch (err) {
    showError(err);
    return null;
  }
}

async function mark(kind: MarkKind, next: boolean) {
  if (!view?.recording) return;
  const videoS = $<HTMLVideoElement>("review-video").currentTime;
  const seg = segmentAt(view, videoS);
  try {
    const v = await invoke<MarkedView>("review_set_mark", { trialId: view.trial_id, kind, videoS, next });
    render(v);
    showError(null);
    const forwarded = kind === "attack_start" && !next && seg !== null && v.rows[seg].camp !== v.marked.camp;
    showNote(
      `${CAMP_LABELS[v.marked.camp]} の${MARK_LABELS[kind]}を ${clock(v.marked.at)} に記録${forwarded ? "（自動で次のキャンプへ。Z で戻せる）" : ""}`,
    );
  } catch (err) {
    showError(err);
  }
}

async function undoMark() {
  if (!view) return;
  try {
    render(await invoke<ReviewView>("review_undo_mark", { trialId: view.trial_id }));
    showNote("直前の印を消した");
  } catch (err) {
    showError(err);
  }
}

// Plays from `seconds`, once the video can seek if it is still loading.
function seek(seconds: number) {
  const video = $<HTMLVideoElement>("review-video");
  if (video.readyState < HTMLMediaElement.HAVE_METADATA) {
    pendingSeek = Math.max(0, seconds);
    pendingPlay = true;
    return;
  }
  pendingSeek = null;
  pendingPlay = false;
  video.currentTime = Math.max(0, seconds);
  void video.play().catch(() => {});
}

/**
 * Opens a trial from elsewhere in the window: the trial history's "録画で見る"
 * (stopped before the trial's start), or an own time in a split table (played
 * from a little before it).
 */
async function openFromHistory({ trialId, at }: ReviewRequest) {
  const select = $<HTMLSelectElement>("review-trial");
  if (![...select.options].some((o) => o.value === String(trialId))) await loadTrials();
  select.value = String(trialId);
  $("review").scrollIntoView({ behavior: "smooth", block: "start" });
  await open(trialId, false, at === undefined);
  const row = at && view?.recording && view.trial_id === trialId ? view.rows[at.row] : undefined;
  const seconds = row && at ? ownSeek(row, at.moment) : null;
  if (seconds !== null) seek(seconds);
}

// The split columns compare against the selected reference, so follow its changes.
let referencesKey: string | null = null;
function onSnapshot(s: { references: unknown; reference_id: string | null }) {
  const key = JSON.stringify([s.references, s.reference_id]);
  if (referencesKey !== null && key !== referencesKey && view) void open(view.trial_id);
  referencesKey = key;
}

window.addEventListener("DOMContentLoaded", () => {
  void loadTrials();
  window.addEventListener("review-trial", (e) => void openFromHistory((e as CustomEvent<ReviewRequest>).detail));
  void listen<{ references: unknown; reference_id: string | null }>("snapshot", (e) => onSnapshot(e.payload));
  // A trial was deleted or moved from the trial history (src/trialedit.ts),
  // or a route was deleted with its trials (src/routeedit.ts: no `trialId`).
  window.addEventListener("trials-changed", async (e) => {
    const { trialId, deleted } = (e as CustomEvent<{ trialId?: number; deleted: boolean }>).detail;
    const ids = await loadTrials();
    if (!view) return;
    const gone = ids ? !ids.has(view.trial_id) : deleted && view.trial_id === trialId;
    if (!gone) {
      if (view.trial_id === trialId && !deleted) void open(trialId);
      return;
    }
    view = null;
    loadedVideo = null;
    const video = $<HTMLVideoElement>("review-video");
    video.removeAttribute("src");
    video.load();
    video.hidden = true;
    for (const id of ["review-rows", "review-info", "review-nearby"]) $(id).innerHTML = "";
    renderSpan();
    showNote("見直していた試行を消した");
  });
  $("review-refresh").addEventListener("click", async () => {
    await loadTrials();
    if (view) await open(view.trial_id, true);
    await refreshRecorded(view === null);
  });
  $("review-trial").addEventListener("change", (e) => {
    const id = (e.target as HTMLSelectElement).value;
    if (id) void open(Number(id), false, true);
  });
  const video = $<HTMLVideoElement>("review-video");
  video.addEventListener("loadedmetadata", () => {
    if (pendingSeek !== null) video.currentTime = pendingSeek;
    if (pendingSeek !== null && pendingPlay) void video.play().catch(() => {});
    pendingSeek = null;
    pendingPlay = false;
    renderSpan();
  });
  for (const event of ["timeupdate", "seeked", "durationchange"]) {
    video.addEventListener(event, renderSpan);
  }
  $("review-rows").addEventListener("click", (e) => {
    // A row, or the button that plays where the most time was lost.
    const target = (e.target as HTMLElement).closest<HTMLElement>("[data-seek]");
    if (target) seek(Number(target.dataset.seek));
  });
  document.addEventListener("keydown", (e) => {
    const target = e.target as HTMLElement;
    if (!view?.recording || e.ctrlKey || e.metaKey || e.altKey) return;
    // Typing in a field, or reading the guide over the review, is not marking.
    if (target.closest("input, select, textarea, dialog")) return;
    const video = $<HTMLVideoElement>("review-video");
    const key = e.key.toLowerCase();
    // Shift+A marks the next camp's attack start (started before this one died).
    if (KEYS[key]) void mark(KEYS[key], e.shiftKey && KEYS[key] === "attack_start");
    else if (key === "z") void undoMark();
    else if (key === "arrowleft") video.currentTime -= SEEK_STEP;
    else if (key === "arrowright") video.currentTime += SEEK_STEP;
    else if (key === " " && target !== video) void (video.paused ? video.play() : video.pause());
    else return;
    e.preventDefault();
  });
});
