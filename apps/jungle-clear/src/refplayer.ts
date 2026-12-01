import { invoke } from "@tauri-apps/api/core";

import type { Camp } from "./splits.ts";
import { anchorTime, embedUrl, videoClock, videoId, videoOffset } from "./refvideo.ts";
import { connect } from "./ytframe.ts";

// The reference's YouTube video, embedded next to the own recording in the
// recording review. Any `[data-ref-video]` element in the window opens it at
// that video second; the browser button opens the same moment on youtube.com.

export type VideoReference = {
  id: string;
  name: string;
  fight_starts: (number | null)[];
  video_url: string | null;
  video_anchor: number | null;
};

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

/** Sends the player a command; set once the page has loaded. */
let command: (func: string, args?: unknown[]) => void = () => {};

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
    ? `この動画はアプリ内で再生できません（YouTube のエラー ${code}）。「ブラウザで開く」で見てください。`
    : `動画を再生できません（YouTube のエラー ${code}）。「ブラウザで開く」で見てください。`;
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
  command = connect(frame(), (event, info) => {
    if (event === "onReady" || event === "initialDelivery") ready = true;
    if (event === "onError") showNote(errorText(info));
    const time = (info as { currentTime?: unknown } | null)?.currentTime;
    if ((event === "infoDelivery" || event === "initialDelivery") && typeof time === "number") {
      ready = true;
      at = time;
    }
  });
});
