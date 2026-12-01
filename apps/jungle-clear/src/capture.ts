// Entering a reference's times while its YouTube video plays: a key press
// turns the playback second into an in-game time and writes it into the next
// empty field of the reference form. The form's text stays the only copy of
// the times, so typed fixes and key presses mix, and undo restores fields.
import { type Camp, clock } from "./splits.ts";
import { anchorTime, firstSpawn, parseClock, videoClock } from "./refvideo.ts";

/** The reference form's fields as typed, in route order. */
export type Draft = { kills: string[]; starts: string[]; anchor: string };

export type Slot = { field: "kill" | "start"; index: number } | { field: "anchor" };
export type Edit = { slot: Slot; value: string };

/** S sets the video anchor (0:55), K the next kill, A the next fight start. */
export type Press = "sync" | "kill" | "start";

/** A video time as `parse_video_time` reads it ("1:02:03.5", "4:13", "-0:05"), or null. */
export function parseVideoClock(text: string): number | null {
  const m = /^(-)?\s*(?:(\d+):(?=\d+:))?(.*)$/.exec(text.trim());
  if (!m) return null;
  const rest = parseClock(m[3]);
  if (rest === null || (m[2] !== undefined && rest >= 3600)) return null;
  const seconds = Number(m[2] ?? 0) * 3600 + rest;
  return m[1] ? -seconds : seconds;
}

/** The camp the next K fills: the first without a kill. */
export function nextKill(d: Draft): number | null {
  const i = d.kills.findIndex((k) => k.trim() === "");
  return i < 0 ? null : i;
}

/**
 * The camp the next A fills: the first from the next kill on without a fight
 * start, so a camp hit before the previous one died takes the next press.
 */
export function nextStart(d: Draft): number | null {
  const from = nextKill(d);
  if (from === null) return null;
  const i = d.starts.findIndex((s, i) => i >= from && s.trim() === "");
  return i < 0 ? null : i;
}

/** The in-game second the video shows at `video`, for a draft whose anchor parses. */
export function gameAt(d: Draft, video: number, firstCamp: Camp): number | null {
  const anchor = parseVideoClock(d.anchor);
  if (anchor === null) return null;
  return anchorTime(parseClock(d.starts[0] ?? ""), firstCamp) + video - anchor;
}

/** The edits a key press at video second `video` makes, or why it makes none. */
export function press(d: Draft, key: Press, video: number, firstCamp: Camp): Edit[] | string {
  if (key === "sync") {
    // The first camp's fight start is the anchor's moment; empty, it reads as the spawn.
    const start: Edit[] =
      d.starts[0]?.trim() === "" ? [{ slot: { field: "start", index: 0 }, value: clock(firstSpawn(firstCamp)) }] : [];
    return [{ slot: { field: "anchor" }, value: videoClock(video) }, ...start];
  }
  const t = gameAt(d, video, firstCamp);
  // Said to the user in the error note, so in the polite form (DESIGN.md「文言」).
  if (t === null) return "先に S で、最初のキャンプを殴り始めた場面を合わせてください";
  if (t < 0) return "ゲーム内 0:00 より前の場面になっています。S で合わせ直してください";
  const index = key === "kill" ? nextKill(d) : nextStart(d);
  if (index === null) {
    return key === "kill"
      ? "全キャンプの撃破が入っています。直すときは Z で取り消すか、欄を空にしてください"
      : "殴り始めを入れられるキャンプがありません（残りのキャンプはすべて入っています）";
  }
  return [{ slot: { field: key, index }, value: clock(t) }];
}

/** Empties every kill, fight start and the video anchor, so S syncs afresh. */
export function clearTimes(d: Draft): Edit[] {
  return [
    ...d.kills.map((_, index): Edit => ({ slot: { field: "kill", index }, value: "" })),
    ...d.starts.map((_, index): Edit => ({ slot: { field: "start", index }, value: "" })),
    { slot: { field: "anchor" }, value: "" },
  ];
}

function read(d: Draft, slot: Slot): string {
  if (slot.field === "anchor") return d.anchor;
  return (slot.field === "kill" ? d.kills : d.starts)[slot.index] ?? "";
}

/** The draft with `edits` applied, and the edits that undo them. */
export function apply(d: Draft, edits: Edit[]): { draft: Draft; undo: Edit[] } {
  const draft = { kills: [...d.kills], starts: [...d.starts], anchor: d.anchor };
  const undo = edits.map((e) => ({ slot: e.slot, value: read(draft, e.slot) })).reverse();
  for (const { slot, value } of edits) {
    if (slot.field === "anchor") draft.anchor = value;
    else (slot.field === "kill" ? draft.kills : draft.starts)[slot.index] = value;
  }
  return { draft, undo };
}

/**
 * What the player last said about its playback: position `time` at `at`
 * (ms, `performance.now()`), going at `rate` while `playing`.
 */
export type Playback = { time: number; at: number; rate: number; playing: boolean };

/** The playback second at `now`: the player reports a few times a second, so run on between reports. */
export function playbackAt(p: Playback, now: number): number {
  return p.playing ? p.time + ((now - p.at) / 1000) * p.rate : p.time;
}

/** The player's info (`infoDelivery`, which carries only what changed) folded into `p` at `now`. */
export function onInfo(
  p: Playback,
  info: { currentTime?: unknown; playerState?: unknown; playbackRate?: unknown },
  now: number,
): Playback {
  const next = { ...p, time: playbackAt(p, now), at: now };
  if (typeof info.currentTime === "number") next.time = info.currentTime;
  if (typeof info.playbackRate === "number") next.rate = info.playbackRate;
  // YT.PlayerState.PLAYING is 1; paused, buffering and ended stop the clock.
  if (typeof info.playerState === "number") next.playing = info.playerState === 1;
  return next;
}

/** YouTube's playback rates that `<` and `>` step through. */
export const RATES = [0.25, 0.5, 0.75, 1] as const;

/** The rate one step slower (`step` -1) or faster (+1) than `rate`. */
export function stepRate(rate: number, step: -1 | 1): number {
  const i = RATES.findIndex((r) => r >= rate - 1e-9);
  const at = i < 0 ? RATES.length - 1 : i;
  return RATES[Math.min(RATES.length - 1, Math.max(0, at + step))];
}
