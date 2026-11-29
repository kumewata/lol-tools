// Where in the reference's YouTube video a moment of the split table is.
// The reference's times are in-game seconds since the trial's start, and
// `offset` is the video second at that start (src-tauri/src/model.rs).
import type { Loss, SplitRow } from "./splits.ts";

/** How far before a moment playback starts, matching the recording review. */
export const LEAD = { kill: 5, start: 1, travel: 2 } as const;

/** The video second of in-game time `t`, `lead` seconds early, never before 0. */
export function videoSecond(t: number, offset: number, lead = 0): number {
  return Math.max(0, t + offset - lead);
}

/** The video id of a stored reference URL (`https://www.youtube.com/watch?v=<id>`), or null. */
export function videoId(url: string | null | undefined): string | null {
  if (!url) return null;
  try {
    const id = new URL(url).searchParams.get("v");
    return id && /^[A-Za-z0-9_-]{11}$/.test(id) ? id : null;
  } catch {
    return null;
  }
}

/** The embedded player for video `id` from `seconds`, on youtube-nocookie.com. */
export function embedUrl(id: string, seconds: number): string {
  const params = new URLSearchParams({
    start: String(Math.floor(Math.max(0, seconds))),
    autoplay: "1",
    enablejsapi: "1",
    playsinline: "1",
    rel: "0",
  });
  return `https://www.youtube-nocookie.com/embed/${id}?${params}`;
}

/** The video seconds the reference's kill and fight start of `row` link to. */
export function rowSeconds(row: SplitRow, offset: number): { kill: number | null; start: number | null } {
  return {
    kill: row.ref_kill === null ? null : videoSecond(row.ref_kill, offset, LEAD.kill),
    start: row.ref_hit === null ? null : videoSecond(row.ref_hit, offset, LEAD.start),
  };
}

/**
 * Where the reference's video shows the moment `loss` names: the walk from a
 * little before the previous kill (the camp's spawn for the first), or the
 * fight from a little before it starts. Null without the reference's times.
 */
export function lossSecond(loss: Loss, row: SplitRow, offset: number): number | null {
  if (row.ref_kill === null || row.ref_segment === null) return null;
  const segmentStart = row.ref_kill - row.ref_segment;
  if (loss.part === "fight") return row.ref_hit === null ? null : videoSecond(row.ref_hit, offset, LEAD.start);
  return videoSecond(segmentStart, offset, LEAD.travel);
}

/** "1:02:03.5", "3:15.0" or "-0:05.0": a video time that parses back as one. */
export function videoClock(seconds: number): string {
  const tenths = Math.round(Math.abs(seconds) * 10);
  const sign = seconds < 0 && tenths > 0 ? "-" : "";
  const h = Math.floor(tenths / 36000);
  const m = Math.floor((tenths - h * 36000) / 600);
  const s = ((tenths - h * 36000 - m * 600) / 10).toFixed(1).padStart(4, "0");
  return h > 0 ? `${sign}${h}:${String(m).padStart(2, "0")}:${s}` : `${sign}${m}:${s}`;
}
