// The reference form's video player for entering times by key (src/capture.ts):
// plays the typed YouTube URL and turns key presses into form entries.
import { type Camp, CAMP_LABELS, clock, escapeHtml } from "./splits.ts";
import { anchorTime, embedUrl, parseClock, videoClock, videoId } from "./refvideo.ts";
import {
  type Draft,
  type Edit,
  type Playback,
  type Press,
  apply,
  clearTimes,
  gameAt,
  nextKill,
  nextStart,
  onInfo,
  parseVideoClock,
  playbackAt,
  press,
  stepRate,
} from "./capture.ts";
import { connect } from "./ytframe.ts";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const PRESSES: Record<string, Press> = { s: "sync", k: "kill", a: "start" };
/** `,` and `.` step this far while paused; arrows skip like the recording review. */
const FINE_STEP = 0.1;
const SKIP = 2;

let route: () => Camp[] = () => [];
/** Called after the form's fields change, to refresh what depends on them. */
let changed = () => {};
let command: (func: string, args?: unknown[]) => void = () => {};
let playback: Playback = { time: 0, at: 0, rate: 1, playing: false };
/** The edits that undo each key press, latest last. */
let undoStack: Edit[][] = [];
/** Why the player cannot play the video; key press messages never hide it. */
let playerError = "";

const inputs = (name: "time" | "start") => [
  ...$("reference-fields").querySelectorAll<HTMLInputElement>(`input[name="${name}"]`),
];

function readDraft(): Draft {
  return {
    kills: inputs("time").map((i) => i.value),
    starts: inputs("start").map((i) => i.value),
    anchor: $<HTMLInputElement>("reference-video-anchor").value,
  };
}

function writeDraft(d: Draft) {
  inputs("time").forEach((input, i) => (input.value = d.kills[i] ?? ""));
  inputs("start").forEach((input, i) => (input.value = d.starts[i] ?? ""));
  $<HTMLInputElement>("reference-video-anchor").value = d.anchor;
  changed();
}

function note(text: string) {
  $("capture-note").textContent = text || playerError;
}

function isOpen(): boolean {
  return !$("capture").hidden;
}

function now(): number {
  return playbackAt(playback, performance.now());
}

/** Forgets the key presses to undo: the form now holds another reference or route. */
export function resetCapture() {
  undoStack = [];
  note("");
  $("capture-last").textContent = "";
}

/** Names what `edits` wrote, so a press shows without scrolling to the fields. */
function describe(edits: Edit[]): string {
  const camps = route();
  return edits
    .filter((e) => e.value !== "")
    .map(({ slot, value }) =>
      slot.field === "anchor"
        ? `動画 ${value} を合わせる場面`
        : `${CAMP_LABELS[camps[slot.index]] ?? ""} の${slot.field === "kill" ? "撃破" : "殴り始め"} ${value}`,
    )
    .join("、");
}

function edit(edits: Edit[] | string) {
  if (typeof edits === "string") return note(edits);
  const { draft, undo } = apply(readDraft(), edits);
  undoStack.push(undo);
  writeDraft(draft);
  note("");
  const wrote = describe(edits);
  $("capture-last").textContent = wrote ? `入れた: ${wrote}` : "時刻を空にした";
}

function undo() {
  const edits = undoStack.pop();
  if (!edits) return note("取り消せる入力がありません");
  writeDraft(apply(readDraft(), edits).draft);
  note("");
  $("capture-last").textContent = "1 つ取り消した";
}

function seek(seconds: number) {
  const time = Math.max(0, seconds);
  command("seekTo", [time, true]);
  playback = { ...playback, time, at: performance.now() };
}

function setRate(rate: number) {
  command("setPlaybackRate", [rate]);
  playback = { ...playback, time: now(), at: performance.now(), rate };
}

function open() {
  const id = videoId($<HTMLInputElement>("reference-video-url").value);
  if (!id) return note("YouTube の動画の URL を入れてください（例: https://www.youtube.com/watch?v=…）");
  const anchor = parseVideoClock($<HTMLInputElement>("reference-video-anchor").value);
  const from = anchor === null ? 0 : Math.max(0, anchor - 5);
  const wasOpen = isOpen();
  $("capture").hidden = false;
  $<HTMLIFrameElement>("capture-frame").src = embedUrl(id, from, false);
  playback = { time: from, at: performance.now(), rate: 1, playing: false };
  playerError = "";
  note("");
  $("capture").focus({ preventScroll: true });
  $("capture").scrollIntoView({ behavior: "smooth", block: "nearest" });
  if (!wasOpen) requestAnimationFrame(tick);
}

function close() {
  $("capture").hidden = true;
  $<HTMLIFrameElement>("capture-frame").removeAttribute("src");
}

/** The key strip last written, so an unchanged frame leaves the DOM alone. */
let shownKeys = "";

/** Shows the playback position, in game time once anchored, and where each key writes. */
function tick() {
  if (!isOpen()) return;
  const d = readDraft();
  const camps = route();
  const video = now();
  const game = camps[0] ? gameAt(d, video, camps[0]) : null;
  const at = `動画 ${videoClock(video)}${game === null ? "" : ` ・ ゲーム内 ${clock(game)}`} ・ ${playback.rate} 倍速`;
  if ($("capture-at").textContent !== at) $("capture-at").textContent = at;

  const camp = (i: number | null) =>
    i === null || !camps[i] ? "（なし）" : `<strong>${escapeHtml(CAMP_LABELS[camps[i]])}</strong>`;
  const keys = [
    `<kbd>S</kbd> ここを ${camp(0)} の殴り始め（ゲーム内 ${clock(anchorTime(parseClock(d.starts[0] ?? ""), camps[0]))}）にする`,
    `<kbd>K</kbd> 撃破 → ${camp(nextKill(d))}`,
    `<kbd>A</kbd> 殴り始め → ${camp(nextStart(d))}`,
    "<kbd>Z</kbd> 取り消し",
    "<kbd>Space</kbd> 再生/停止",
    "<kbd>,</kbd><kbd>.</kbd> 0.1 秒",
    "<kbd>←</kbd><kbd>→</kbd> 2 秒",
    "<kbd>&lt;</kbd><kbd>&gt;</kbd> 速度",
  ].join(" ・ ");
  if (shownKeys !== keys) $("capture-keys").innerHTML = shownKeys = keys;
  requestAnimationFrame(tick);
}

function onKey(e: KeyboardEvent) {
  if (!isOpen() || e.ctrlKey || e.metaKey || e.altKey) return;
  // Typing in a field, or reading the guide over the form, is not entering times.
  if (e.target instanceof Element && e.target.closest("input, select, textarea, dialog")) return;
  const camps = route();
  const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
  if (PRESSES[key] && camps[0]) edit(press(readDraft(), PRESSES[key], now(), camps[0]));
  else if (key === "z") undo();
  else if (key === " ") command(playback.playing ? "pauseVideo" : "playVideo");
  else if (key === "," || key === ".") {
    const t = now();
    command("pauseVideo");
    playback = { ...playback, playing: false };
    seek(t + (key === "," ? -FINE_STEP : FINE_STEP));
  } else if (key === "ArrowLeft" || key === "ArrowRight") seek(now() + (key === "ArrowLeft" ? -SKIP : SKIP));
  else if (key === "<" || key === ">") setRate(stepRate(playback.rate, key === "<" ? -1 : 1));
  else return;
  e.preventDefault();
  // The recording review listens on the document for A, Z and the arrows too.
  e.stopPropagation();
}

export function installCapture(options: { route: () => Camp[]; changed: () => void }) {
  route = options.route;
  changed = options.changed;
  const frame = $<HTMLIFrameElement>("capture-frame");
  command = connect(frame, (event, info) => {
    if (event === "onError") {
      playerError = `この動画はアプリ内で再生できません（YouTube のエラー ${info}）。時刻は手で入れてください。`;
      note("");
    }
    if (event === "onPlaybackRateChange" && typeof info === "number") {
      playback = onInfo(playback, { playbackRate: info }, performance.now());
    }
    if (event === "onStateChange" && typeof info === "number") {
      playback = onInfo(playback, { playerState: info }, performance.now());
    }
    if ((event === "infoDelivery" || event === "initialDelivery") && info && typeof info === "object") {
      playback = onInfo(playback, info, performance.now());
    }
  });
  $("capture-open").addEventListener("click", open);
  $("capture-close").addEventListener("click", close);
  $("capture-clear").addEventListener("click", () => edit(clearTimes(readDraft())));
  for (const button of $("capture-rates").querySelectorAll<HTMLButtonElement>("button[data-rate]")) {
    button.addEventListener("click", () => setRate(Number(button.dataset.rate)));
  }
  window.addEventListener("keydown", onKey, true);
  // Keys typed while the player has focus go to YouTube, not here: take focus
  // back after a click in the player (its controls still get the click).
  window.addEventListener("blur", () => {
    setTimeout(() => {
      if (isOpen() && document.activeElement === frame) $("capture").focus({ preventScroll: true });
    });
  });
}
