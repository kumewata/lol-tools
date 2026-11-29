import { invoke } from "@tauri-apps/api/core";

import type { Camp } from "./splits.ts";
import { anchorTime, embedUrl, videoClock, videoId, videoOffset } from "./refvideo.ts";

// The reference's YouTube video, embedded next to the own recording in the
// recording review. Any `[data-ref-video]` element in the window opens it at
// that video second; the browser button opens the same moment on youtube.com.
// The player is driven by postMessage (the IFrame Player API's protocol),
// which needs no YouTube script in the page.

export type VideoReference = {
  id: string;
  name: string;
  fight_starts: (number | null)[];
  video_url: string | null;
  video_anchor: number | null;
};

const ORIGIN = "https://www.youtube-nocookie.com";
const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

let reference: VideoReference | null = null;
/** The video second at the reference's in-game 0:00. */
let offset: number | null = null;
/** The video in the frame, and whether its player answers postMessage yet. */
let loaded: string | null = null;
let ready = false;
/** The last known playback second, to open the same moment in a browser. */
let at = 0;

function frame(): HTMLIFrameElement {
  return $<HTMLIFrameElement>("ref-video-frame");
}

function post(message: object) {
  frame().contentWindow?.postMessage(JSON.stringify(message), ORIGIN);
}

function command(func: string, args: unknown[] = []) {
  post({ event: "command", func, args, id: 1, channel: "widget" });
}

function showNote(text: string | null) {
  $("ref-video-note").textContent = text ?? "";
  $("ref-video-note").hidden = !text;
}

/**
 * Lays the two videos side by side while both are shown, letting the review
 * take the window's width so neither video is squeezed (src/styles.css).
 */
export function layoutVideos() {
  const both = !$("ref-video").hidden && !$("review-video").hidden;
  $("review-videos").classList.toggle("both", both);
  $("review").classList.toggle("wide", both);
}

function close() {
  $("ref-video").hidden = true;
  frame().removeAttribute("src");
  loaded = null;
  ready = false;
  layoutVideos();
}

/**
 * Follows the selected reference, whose route starts at `firstCamp`; a change
 * of video closes the player.
 */
export function setReference(next: VideoReference | null, firstCamp: Camp | undefined) {
  const anchor = next && videoId(next.video_url) ? next.video_anchor : null;
  const usable = anchor === null ? null : next;
  if (videoId(usable?.video_url) !== videoId(reference?.video_url)) close();
  reference = usable;
  offset = anchor === null ? null : videoOffset(anchor, anchorTime(next?.fight_starts[0], firstCamp));
  $("ref-video-title").textContent = reference ? `お手本「${reference.name}」の動画` : "";
}

async function openInBrowser(seconds: number) {
  if (!reference) return;
  try {
    await invoke("open_reference_video", { referenceId: reference.id, at: seconds });
    showNote(null);
  } catch (err) {
    showNote(String(err));
  }
}

/** The split table's option that links the reference's times to its video. */
export function refVideoOption(): { offset: number } | null {
  return offset === null ? null : { offset };
}

/** Shows the reference's video from video second `seconds`. */
export function play(seconds: number) {
  const id = videoId(reference?.video_url);
  if (!id) return;
  at = seconds;
  const panel = $("ref-video");
  panel.hidden = false;
  layoutVideos();
  if (loaded === id && ready) {
    command("seekTo", [seconds, true]);
    command("playVideo");
  } else {
    loaded = id;
    ready = false;
    frame().src = embedUrl(id, seconds);
  }
  showNote(null);
  $("ref-video-at").textContent = `${videoClock(seconds)} から`;
  panel.scrollIntoView({ behavior: "smooth", block: "nearest" });
}

/** YouTube's player error codes, for what to tell the user. */
function errorText(code: unknown): string {
  const embedding = code === 101 || code === 150 || code === 153;
  return embedding
    ? `この動画はアプリ内で再生できない（YouTube のエラー ${code}）。「ブラウザで開く」で見る。`
    : `動画を再生できない（YouTube のエラー ${code}）。「ブラウザで開く」で見る。`;
}

window.addEventListener("DOMContentLoaded", () => {
  document.addEventListener("click", (e) => {
    const target = (e.target as HTMLElement).closest<HTMLElement>("[data-ref-video]");
    if (!target) return;
    e.preventDefault();
    e.stopPropagation(); // a row of the review would also seek the own recording
    play(Number(target.dataset.refVideo));
  }, true);
  $("ref-video-browser").addEventListener("click", () => void openInBrowser(at));
  $("ref-video-close").addEventListener("click", close);
  // Asks the player for its events (its time and errors) once it has loaded.
  frame().addEventListener("load", () => {
    if (frame().src) post({ event: "listening", id: 1, channel: "widget" });
  });
  window.addEventListener("message", (e) => {
    if (e.origin !== ORIGIN || e.source !== frame().contentWindow || typeof e.data !== "string") return;
    let data: { event?: string; info?: unknown };
    try {
      data = JSON.parse(e.data);
    } catch {
      return;
    }
    if (data.event === "onReady" || data.event === "initialDelivery") ready = true;
    if (data.event === "onError") showNote(errorText(data.info));
    const info = data.info as { currentTime?: unknown } | null;
    if ((data.event === "infoDelivery" || data.event === "initialDelivery") && typeof info?.currentTime === "number") {
      ready = true;
      at = info.currentTime;
    }
  });
});
