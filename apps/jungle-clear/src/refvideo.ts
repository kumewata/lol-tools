// Where in the reference's YouTube video a moment of the split table is.
// The reference's times are in-game seconds since the trial's start, and
// `offset` is the video second at that start. A reference stores the video
// second of its anchor instead (`video_anchor` in src-tauri/src/model.rs).
import type { Camp, Loss, SplitRow } from "./splits.ts";

/** When `camp` first spawns, as `Camp::first_spawn` in src-tauri/src/model.rs. */
export function firstSpawn(camp: Camp): number {
  return camp === "gromp" ? 67 : 55;
}

/**
 * The in-game time a reference's video anchor shows: its first camp's fight
 * start, or without one the spawn of `firstCamp` (`Reference::anchor_time`).
 */
export function anchorTime(firstStart: number | null | undefined, firstCamp: Camp | undefined): number {
  return firstStart ?? (firstCamp ? firstSpawn(firstCamp) : 55);
}

/** A typed-in clock ("0:58.5", "58.5") as `parse_clock` reads it, or null. */
export function parseClock(text: string): number | null {
  const m = /^(?:(\d+):)?(\d+(?:\.\d+)?)$/.exec(text.trim());
  if (!m) return null;
  const s = Number(m[2]);
  if (m[1] !== undefined && s >= 60) return null;
  return Number(m[1] ?? 0) * 60 + s;
}

/**
 * The label before the video anchor field: which moment of the video to type
 * in, for a reference whose first camp is `firstCamp` (named `name`) and
 * fight starts there at `firstStart` (null when it has none).
 */
export function anchorLabel(
  firstStart: number | null,
  firstCamp: Camp | undefined,
  name: string,
  typed = true,
): string {
  const camp = name ? `（${name}）` : "";
  const at = videoClock(anchorTime(firstStart, firstCamp));
  if (firstStart !== null) return `最初のキャンプ${camp}を殴り始めた場面（ゲーム内 ${at}）が動画の`;
  // Before anything is typed, nothing is missing yet (inventory #14).
  const why = typed ? "お手本に殴り始めがないので、" : "";
  return `${why}最初のキャンプ${camp}が出現した場面（ゲーム内 ${at}）が動画の`;
}

/** The video second at in-game 0:00 for a video `anchor` shown at in-game `anchorAt`. */
export function videoOffset(anchor: number, anchorAt: number): number {
  return anchor - anchorAt;
}

/** How far before a moment playback starts, matching the recording review. */
export const LEAD = { kill: 5, start: 1, travel: 2 } as const;

/** The video second of in-game time `t`, `lead` seconds early, never before 0. */
export function videoSecond(t: number, offset: number, lead = 0): number {
  return Math.max(0, t + offset - lead);
}

/** Hosts a reference video may be on, with the paths that carry the id (`YOUTUBE_HOSTS` in src-tauri/src/model.rs). */
const YOUTUBE_PATHS: Record<string, string[]> = {
  "youtube.com": ["watch", "embed/", "shorts/", "live/"],
  "www.youtube.com": ["watch", "embed/", "shorts/", "live/"],
  "m.youtube.com": ["watch", "embed/", "shorts/", "live/"],
  "youtu.be": [""],
  "youtube-nocookie.com": ["embed/"],
  "www.youtube-nocookie.com": ["embed/"],
};

/**
 * The video id of a YouTube URL as `youtube_video_id` reads it (a stored
 * `https://www.youtube.com/watch?v=<id>`, or a typed `youtu.be/<id>` and the
 * like, with or without `https://`), or null.
 */
export function videoId(url: string | null | undefined): string | null {
  if (!url?.trim()) return null;
  let parsed: URL;
  try {
    const text = url.trim();
    parsed = new URL(/^[a-z]+:\/\//i.test(text) ? text : `https://${text}`);
  } catch {
    return null;
  }
  const paths = YOUTUBE_PATHS[parsed.hostname];
  if (!paths || !/^https?:$/.test(parsed.protocol) || parsed.username || parsed.port) return null;
  const path = parsed.pathname.slice(1);
  const id =
    path === "watch" && paths.includes("watch")
      ? parsed.searchParams.get("v")
      : paths
          .filter((p) => p !== "watch")
          .map((p) => (path.startsWith(p) ? path.slice(p.length).replace(/\/+$/, "") : null))
          .find((id) => id !== null);
  return id && /^[A-Za-z0-9_-]{11}$/.test(id) ? id : null;
}

/** The embedded player for video `id` from `seconds`, on youtube-nocookie.com. */
export function embedUrl(id: string, seconds: number, autoplay = true): string {
  const params = new URLSearchParams({
    start: String(Math.floor(Math.max(0, seconds))),
    autoplay: autoplay ? "1" : "0",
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
