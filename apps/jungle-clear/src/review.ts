import { convertFileSrc, invoke } from "@tauri-apps/api/core";

// Reviewing a trial on the LoL Guide recording. Mirrors src-tauri/src/review.rs.
type Camp = "blue" | "gromp" | "wolves" | "raptors" | "red" | "krugs" | "scuttle";
type Status = "in_progress" | "completed" | "aborted";
type MarkKind = "attack_start" | "leave_start";
type TrialSummary = {
  id: number;
  route_name: string;
  status: Status;
  kills: number;
  camps: number;
  last_kill: number | null;
};
type ReviewRow = {
  camp: Camp;
  kill: number | null;
  seek: number | null;
  leave_start: number | null;
  attack_start: number | null;
  movement: number | null;
  combat: number | null;
};
type ReviewView = {
  trial_id: number;
  route_name: string;
  status: Status;
  recording: { id: string; video_path: string; started_at_ms: number } | null;
  rows: ReviewRow[];
  recordings_dir: string | null;
};

const CAMP_LABELS: Record<Camp, string> = {
  blue: "青バフ",
  gromp: "グロンプ",
  wolves: "ウルフ",
  raptors: "ラプター",
  red: "赤バフ",
  krugs: "クルーグ",
  scuttle: "スカトル",
};
const STATUS_LABELS: Record<Status, string> = {
  in_progress: "計測中",
  completed: "完走",
  aborted: "中断",
};
const KEYS: Record<string, MarkKind> = { a: "attack_start", d: "leave_start" };
const SEEK_STEP = 2;

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

function clock(seconds: number | null): string {
  if (seconds === null) return "";
  const m = Math.floor(seconds / 60);
  const s = (seconds - m * 60).toFixed(1).padStart(4, "0");
  return `${m}:${s}`;
}

function duration(seconds: number | null): string {
  return seconds === null ? "" : `${seconds.toFixed(1)}秒`;
}

let view: ReviewView | null = null;
let loadedVideo: string | null = null;

function showError(err: unknown) {
  $("review-error").textContent = err ? String(err) : "";
  $("review-error").hidden = !err;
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
    $("review-info").textContent = `録画 ${v.recording.id.slice(0, 8)}（${started} 開始）`;
  } else {
    loadedVideo = null;
    video.removeAttribute("src");
    video.load();
    $("review-info").textContent = `この試行の録画が見つからない（探した場所: ${v.recordings_dir ?? "ビデオフォルダが分からない"}）`;
  }
  video.hidden = !v.recording;
  $("review-rows").innerHTML = `<table>
    <thead><tr>
      <th>キャンプ</th><th>撃破</th><th title="D キー">離脱開始</th><th title="A キー">殴り始め</th>
      <th title="離脱開始から殴り始めまで">移動</th><th title="殴り始めから撃破まで">戦闘</th>
    </tr></thead>
    <tbody>${v.rows
      .map(
        (r) => `<tr${r.seek === null ? "" : ` class="seekable" data-seek="${r.seek}" title="撃破の少し前から再生"`}>
          <td>${CAMP_LABELS[r.camp]}</td>
          <td>${clock(r.kill)}</td>
          <td class="sub">${clock(r.leave_start)}</td>
          <td class="sub">${clock(r.attack_start)}</td>
          <td>${duration(r.movement)}</td>
          <td>${duration(r.combat)}</td>
        </tr>`,
      )
      .join("")}</tbody>
  </table>`;
}

async function open(trialId: number, rescan = false) {
  try {
    render(await invoke<ReviewView>("review_open", { trialId, rescan }));
    showError(null);
  } catch (err) {
    showError(err);
  }
}

async function loadTrials() {
  try {
    const trials = await invoke<TrialSummary[]>("review_trials");
    const select = $<HTMLSelectElement>("review-trial");
    const selected = select.value;
    select.innerHTML =
      `<option value="">試行を選ぶ</option>` +
      trials
        .map((t) => {
          const label = [
            t.route_name,
            STATUS_LABELS[t.status],
            `${t.kills}/${t.camps}`,
            `最終撃破 ${clock(t.last_kill)}`,
          ].join(" ・ ");
          return `<option value="${t.id}">${label}</option>`;
        })
        .join("");
    select.value = trials.some((t) => String(t.id) === selected) ? selected : "";
  } catch (err) {
    showError(err);
  }
}

async function mark(kind: MarkKind) {
  if (!view?.recording) return;
  const videoS = $<HTMLVideoElement>("review-video").currentTime;
  try {
    render(await invoke<ReviewView>("review_set_mark", { trialId: view.trial_id, kind, videoS }));
    showError(null);
  } catch (err) {
    showError(err);
  }
}

async function undoMark() {
  if (!view) return;
  try {
    render(await invoke<ReviewView>("review_undo_mark", { trialId: view.trial_id }));
  } catch (err) {
    showError(err);
  }
}

function seek(seconds: number) {
  const video = $<HTMLVideoElement>("review-video");
  video.currentTime = Math.max(0, seconds);
  void video.play().catch(() => {});
}

window.addEventListener("DOMContentLoaded", () => {
  void loadTrials();
  $("review-refresh").addEventListener("click", async () => {
    await loadTrials();
    if (view) await open(view.trial_id, true);
  });
  $("review-trial").addEventListener("change", (e) => {
    const id = (e.target as HTMLSelectElement).value;
    if (id) void open(Number(id));
  });
  $("review-rows").addEventListener("click", (e) => {
    const row = (e.target as HTMLElement).closest<HTMLElement>("tr[data-seek]");
    if (row) seek(Number(row.dataset.seek));
  });
  document.addEventListener("keydown", (e) => {
    const target = e.target as HTMLElement;
    if (!view?.recording || e.ctrlKey || e.metaKey || e.altKey) return;
    if (target.closest("input, select, textarea")) return;
    const video = $<HTMLVideoElement>("review-video");
    const key = e.key.toLowerCase();
    if (KEYS[key]) void mark(KEYS[key]);
    else if (key === "z") void undoMark();
    else if (key === "arrowleft") video.currentTime -= SEEK_STEP;
    else if (key === "arrowright") video.currentTime += SEEK_STEP;
    else if (key === " " && target !== video) void (video.paused ? video.play() : video.pause());
    else return;
    e.preventDefault();
  });
});
