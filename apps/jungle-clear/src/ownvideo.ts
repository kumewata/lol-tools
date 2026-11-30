import { invoke } from "@tauri-apps/api/core";

import type { OwnMoment } from "./splits.ts";

// Which finished trials have a recording, so the trial history and
// the current trial link their own times to it only where it can play them.
// A click opens the trial in the recording review (src/review.ts) and plays
// that moment.

/** What a click on an own time outside the review asks the review to open. */
export type ReviewRequest = { trialId: number; at?: { row: number; moment: OwnMoment } };

let recorded = new Set<number>();
/** Whether `recorded` has been read at least once. */
let known = false;

/** Asks which trials have a recording; tells the window when that changed. */
export async function refreshRecorded(rescan = false) {
  try {
    const ids = await invoke<number[]>("review_recorded", { rescan });
    const next = new Set(ids);
    const changed = !known || next.size !== recorded.size || ids.some((id) => !recorded.has(id));
    recorded = next;
    known = true;
    if (changed) window.dispatchEvent(new Event("recorded-trials"));
  } catch {
    // Without the list the own times stay plain; "録画で見る" still works.
  }
}

/** Whether finished trial `trialId` surely has no recording: false until the list is read. */
export function lacksRecording(trialId: number): boolean {
  return known && !recorded.has(trialId);
}

/** The split table's `ownVideo` for trial `trialId`, or undefined when it has no recording. */
export function trialOwnVideo(trialId: number): ((row: unknown, index: number, moment: OwnMoment) => string) | undefined {
  if (!recorded.has(trialId)) return undefined;
  return (_row, index, moment) => `data-own-video="${trialId}" data-row="${index}" data-moment="${moment}"`;
}

/** The review request of a clicked own time (from `trialOwnVideo`'s attributes), or null. */
export function ownVideoRequest(target: EventTarget | null): ReviewRequest | null {
  const el = (target as HTMLElement | null)?.closest<HTMLElement>("[data-own-video]");
  if (!el) return null;
  return {
    trialId: Number(el.dataset.ownVideo),
    at: { row: Number(el.dataset.row), moment: el.dataset.moment as OwnMoment },
  };
}
