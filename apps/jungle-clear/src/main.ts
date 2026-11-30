import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import {
  type Breakdown,
  type Camp,
  type Loss,
  type SplitRow,
  type Status,
  CAMP_LABELS,
  STATUS_LABELS,
  clock,
  dateTime,
  deltaSummary,
  escapeHtml,
  installDetailToggle,
  splitTable,
} from "./splits";
import { refVideoOption, setReference } from "./refplayer";
import { anchorLabel, parseClock, videoClock } from "./refvideo";
import { installCapture, resetCapture } from "./captureui";
import { installTrialEdit } from "./trialedit";
import { saveThenReset } from "./form";
import { type Route, type RouteUse, installRouteEdit, routeListHtml, routeLocks } from "./routeedit";
import { type ReviewRequest, lacksRecording, ownVideoRequest, refreshRecorded, trialOwnVideo } from "./ownvideo";
import {
  type Stats,
  type StatsFilter,
  PERIODS,
  championOptions,
  championValue,
  parseChampion,
  parsePeriod,
  periodValue,
  statsBody,
} from "./stats";

// Mirrors the Rust `Snapshot` in src-tauri/src/lib.rs.
type Reference = {
  id: string;
  route_id: string;
  name: string;
  kills: number[];
  fight_starts: (number | null)[];
  video_url: string | null;
  video_anchor: number | null;
  champion: string | null;
};
type Mark = { kind: "attack_start" | "leave_start"; game_time: number };
type TrialView = {
  id: number;
  route_id: string;
  started_at: number;
  started_at_ms: number | null;
  kills: number[];
  hits: (number | null)[];
  status: Status;
  marks: Mark[];
  champion: string | null;
  rows: SplitRow[];
  ignored_kills: number;
  loss: Loss | null;
  breakdown: Breakdown | null;
  movable_to: string[];
};
type Snapshot = {
  connected: boolean;
  /** Set while the connected game is not the practice tool; "" when it gave no mode. */
  other_mode: string | null;
  game_time: number | null;
  trial_time: number | null;
  routes: Route[];
  /** What uses each user-made route. */
  route_uses: RouteUse[];
  route: Route;
  references: Reference[];
  reference_id: string | null;
  current: TrialView | null;
  history: TrialView[];
  stats_filter: StatsFilter;
  stats: Stats;
  /** Whether practice-tool games make trials (and recordings) at all. */
  record_trials: boolean;
  /** Trials were turned on mid-trial: the next reset starts the first recorded one. */
  awaiting_reset: boolean;
  recording: RecordStatus;
};
/** Recording of the game window, as `RecordStatus` in src-tauri/src/capture/mod.rs. */
type RecordStatus = {
  enabled: boolean;
  supported: boolean;
  recording: string | null;
  error: string | null;
};

const $ =<T extends HTMLElement>(id: string) => document.getElementById(id) as T;

function lastKill(trial: TrialView): number | null {
  const done = trial.rows.filter((r) => r.kill !== null);
  return done.length ? done[done.length - 1].kill : null;
}

/** Replaces a select's options only when they change, so an open dropdown stays open. */
function setOptions(select: HTMLSelectElement, options: [string, string][], selected: string) {
  const key = JSON.stringify(options);
  if (select.dataset.key !== key) {
    select.innerHTML = options
      .map(([value, label]) => `<option value="${escapeHtml(value)}">${escapeHtml(label)}</option>`)
      .join("");
    select.dataset.key = key;
  }
  select.value = selected;
}

/** Plain-text label of a completed trial for the "make it a reference" picker. */
function trialLabel(t: TrialView): string {
  const attacks = t.marks.filter((m) => m.kind === "attack_start").length;
  const last = t.rows[t.rows.length - 1]?.total_delta;
  return [
    t.champion,
    `最終撃破 ${clock(lastKill(t))}`,
    last == null ? null : `総合差 ${last > 0 ? "+" : ""}${last.toFixed(1)}`,
    `殴り始めの印 ${attacks}/${t.kills.length}`,
  ]
    .filter(Boolean)
    .join(" ・ ");
}

/** Camps the trial really killed: kills before their camp spawned are left out. */
function keptKills(t: TrialView): number {
  return t.kills.length - t.ignored_kills;
}

/** Says why a trial's table stops early: a kill recorded before its camp spawned. */
function earlyKillNote(t: TrialView): string {
  if (t.ignored_kills === 0) return "";
  return `<span class="gap" title="キャンプが湧く前（0:55、グロンプは 1:07）の撃破は、ショップの返金などを撃破と誤検出したもの。その撃破から先は表と集計に入れない">湧く前の撃破 ${t.ignored_kills} 件を除外</span>`;
}

let renderedRouteKey: string | null = null;
let latest: Snapshot | null = null;
/** The reference the input form overwrites; null while it adds a new one. */
let editingId: string | null = null;

const referenceInputs = (name: "time" | "start") => [
  ...$("reference-fields").querySelectorAll<HTMLInputElement>(`input[name="${name}"]`),
];

function setEditing(reference: Reference | null) {
  editingId = reference?.id ?? null;
  resetCapture();
  $<HTMLInputElement>("reference-name").value = reference?.name ?? "";
  $<HTMLInputElement>("reference-champion").value = reference?.champion ?? "";
  referenceInputs("time").forEach((input, i) => {
    input.value = reference ? clock(reference.kills[i]) : "";
  });
  referenceInputs("start").forEach((input, i) => {
    const start = reference?.fight_starts[i];
    input.value = start == null ? "" : clock(start);
  });
  $<HTMLInputElement>("reference-video-url").value = reference?.video_url ?? "";
  const anchor = reference?.video_anchor;
  $<HTMLInputElement>("reference-video-anchor").value = anchor == null ? "" : videoClock(anchor);
  showAnchorLabel();
  $("reference-editing").hidden = !reference;
  $("reference-editing-text").textContent = reference ? `「${reference.name}」を編集中` : "";
  $("reference-submit").textContent = reference ? "上書きして選ぶ" : "保存して選ぶ";
}
/** Names the moment the video field wants, from the first camp's typed fight start. */
function showAnchorLabel() {
  const first = referenceInputs("start")[0];
  const camp = latest?.route.camps[0];
  $("reference-video-anchor-label").textContent = anchorLabel(
    first ? parseClock(first.value) : null,
    camp,
    camp ? CAMP_LABELS[camp] : "",
  );
}

/** History entries the user expanded; the list is rebuilt on every snapshot. */
const openTrials = new Set<number>();
/** The finished trials last asked about for recordings; a new one asks again. */
let finishedKey: string | null = null;

/** Own times link to the recording once the trial is finished and has one. */
function ownVideo(t: TrialView) {
  return t.status === "in_progress" ? undefined : trialOwnVideo(t.id);
}

function render(s: Snapshot) {
  latest = s;
  const otherMode = s.other_mode !== null;
  const practice = s.connected && !otherMode;
  const trialsOff = !s.record_trials;
  $("status").textContent = otherMode
    ? "練習ツール以外"
    : s.connected
      ? trialsOff
        ? "接続中・記録オフ"
        : "接続中"
      : "ゲーム待ち";
  $("status").classList.toggle("connected", practice && !trialsOff);
  $("status").classList.toggle("other-mode", otherMode);
  $("status").classList.toggle("trials-off", practice && trialsOff);
  const notice = $("mode-notice");
  notice.textContent = otherMode
    ? `練習ツール以外のモード（${s.other_mode || "不明"}）なので記録していません。記録は練習ツールのときだけ行います。`
    : practice && trialsOff
      ? "記録オフ：練習ツールに接続していますが、試行を保存せず、録画もしません。記録するときは上部の「記録」に印を付けてください（次のリセットから記録します）。"
      : "";
  notice.hidden = notice.textContent === "";
  notice.classList.toggle("trials-off", !otherMode && practice && trialsOff);
  $("clock").textContent = clock(s.trial_time);
  $<HTMLInputElement>("trials-enabled").checked = s.record_trials;
  renderRecording(s.recording, s.record_trials);
  $<HTMLButtonElement>("split").disabled = s.current === null;
  $<HTMLButtonElement>("undo").disabled = s.current === null;

  setOptions($("route"), s.routes.map((r) => [r.id, r.name]), s.route.id);
  setOptions(
    $("reference"),
    [["", "なし"], ...s.references.map((r): [string, string] => [r.id, r.champion ? `${r.name}（${r.champion}）` : r.name])],
    s.reference_id ?? "",
  );
  $<HTMLButtonElement>("delete-reference").disabled = s.reference_id === null;
  $<HTMLButtonElement>("edit-reference").disabled = s.reference_id === null;
  const selected = s.references.find((r) => r.id === s.reference_id) ?? null;
  setReference(selected, s.routes.find((r) => r.id === selected?.route_id)?.camps[0]);
  const refVideo = refVideoOption();

  const current = s.current;
  $("trial-title").innerHTML = current
    ? `現在の試行（${STATUS_LABELS[current.status]}、${keptKills(current)}/${s.route.camps.length}） ${deltaSummary(current.rows)}`
    : trialsOff
      ? "現在の試行（記録オフ）"
      : "現在の試行";
  const paused = trialsOff
    ? "記録オフ：試行は保存しない。録画もしない。"
    : s.awaiting_reset
      ? "記録オン：次のリセットから記録する。いまの試行は記録を始める前に始まったので、保存しない。"
      : null;
  $("current").innerHTML = paused ? `<p class="trials-paused">${paused}</p>` : splitTable(
    current?.rows ??
      s.route.camps.map((camp) => ({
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
        ref_kill: null,
        ref_hit: null,
        ref_start_source: null,
        ref_segment: null,
        ref_travel: null,
        ref_fight: null,
        segment_delta: null,
        total_delta: null,
        hit_delta: null,
        travel_delta: null,
        fight_delta: null,
      })),
    { loss: current?.loss, breakdown: current?.breakdown, refVideo, ownVideo: current ? ownVideo(current) : undefined },
  );

  $("history").innerHTML = s.history.length
    ? s.history
        .map(
          (t) => `<details data-id="${t.id}"${openTrials.has(t.id) ? " open" : ""}>
            <summary>${[dateTime(t.started_at_ms), escapeHtml(t.champion ?? "チャンピオン不明"), STATUS_LABELS[t.status], `${keptKills(t)}キャンプ`, `最終撃破 ${clock(lastKill(t))}`, deltaSummary(t.rows), earlyKillNote(t)].filter(Boolean).join(" ・ ")}${
              t.status === "in_progress"
                ? ""
                : lacksRecording(t.id)
                  ? ` <span class="no-recording" title="この試行に結び付いた録画が、録画のフォルダに見つからない">録画なし</span>`
                  : ` <button type="button" class="link" data-review="${t.id}" title="この試行を「録画で見直す」で開く">録画で見る</button>`
            } <button type="button" class="link" data-edit-trial="reroute" data-trial="${t.id}" title="別のルートで走った試行を、そのルートの試行にする">ルートを変える</button> <button type="button" class="link" data-edit-trial="delete" data-trial="${t.id}" title="この試行を表と集計から消す">消す</button></summary>
            ${splitTable(t.rows, { loss: t.loss, breakdown: t.breakdown, refVideo, ownVideo: ownVideo(t) })}
          </details>`,
        )
        .join("")
    : `<p class="hint">まだ記録がない。</p>`;

  renderStats(s);
  renderRoutes(s);

  const finished = JSON.stringify(
    [...(s.current ? [s.current] : []), ...s.history].filter((t) => t.status !== "in_progress").map((t) => t.id),
  );
  if (finished !== finishedKey) {
    finishedKey = finished;
    void refreshRecorded();
  }

  const completed = s.history.filter((t) => t.status === "completed" && t.ignored_kills === 0);
  const fromTrial = $<HTMLSelectElement>("reference-trial");
  setOptions(
    fromTrial,
    [
      ["", "試行を選ぶ"],
      ...completed.map((t): [string, string] => [String(t.id), trialLabel(t)]),
    ],
    completed.some((t) => String(t.id) === fromTrial.value) ? fromTrial.value : "",
  );

  // Reordering the selected route changes its camps but not its id.
  const routeKey = JSON.stringify([s.route.id, s.route.camps]);
  if (renderedRouteKey !== routeKey) {
    renderedRouteKey = routeKey;
    $("reference-fields").innerHTML = s.route.camps
      .map(
        (camp) => `<fieldset>
          <legend>${CAMP_LABELS[camp]}</legend>
          <label>撃破 <input name="time" placeholder="1:42.3" required /></label>
          <label>殴り始め <input name="start" placeholder="任意" /></label>
        </fieldset>`,
      )
      .join("");
    resetCapture();
    showAnchorLabel();
  }
  // Switching routes or deleting the reference ends the edit.
  if (editingId !== null && !s.references.some((r) => r.id === editingId)) setEditing(null);
}

function renderStats(s: Snapshot) {
  const filter = s.stats_filter;
  setOptions($("stats-champion"), championOptions(s.stats, filter.champion), championValue(filter.champion));
  setOptions($("stats-period"), PERIODS, periodValue(filter.period));
  $<HTMLInputElement>("stats-aborted").checked = filter.include_aborted;
  $("stats-body").innerHTML = statsBody(s.stats, filter);
  const names = s.stats.champions.map((n) => `<option value="${escapeHtml(n)}"></option>`).join("");
  if ($("champion-names").innerHTML !== names) $("champion-names").innerHTML = names;
}

/**
 * The header's recording switch and what the recorder is doing. Without
 * trials nothing is recorded, so the switch is greyed out but keeps its value.
 */
function renderRecording(r: RecordStatus, trials: boolean) {
  const toggle = $<HTMLInputElement>("record-enabled");
  toggle.checked = r.enabled;
  toggle.disabled = !r.supported || !trials;
  $("record-label").classList.toggle("disabled", !trials);
  $("record-label").title = trials
    ? "ゲームの画面を録画する（Windows のみ）"
    : "記録オフのあいだは録画しない。「記録」に印を付けると使える";
  const status = $("record-status");
  const text = !r.supported
    ? "録画は Windows のみ"
    : r.recording
      ? "録画中"
      : r.enabled && trials && r.error
        ? "録画できない"
        : "";
  status.textContent = text;
  status.title = r.error ?? "";
  status.hidden = text === "";
  status.classList.toggle("recording", r.recording !== null);
  status.classList.toggle("error", r.recording === null && r.error !== null);
}

/** Saves the stats filter with one field changed. */
function setStatsFilter(change: Partial<StatsFilter>) {
  if (latest) void call("set_stats_filter", { filter: { ...latest.stats_filter, ...change } });
}

/** Runs a command and renders its snapshot. Returns whether it succeeded. */
async function call(command: string, args: Record<string, unknown> = {}): Promise<boolean> {
  try {
    render(await invoke<Snapshot>(command, args));
    $("error").hidden = true;
    return true;
  } catch (err) {
    $("error").textContent = String(err);
    $("error").hidden = false;
    return false;
  }
}

let routeDraft: Camp[] = [];
/** The route the route form reorders; null while it makes a new one. */
let reorderingId: string | null = null;

function renderDraft() {
  $("route-draft").textContent = routeDraft.length
    ? routeDraft.map((c) => CAMP_LABELS[c]).join(" → ")
    : "（キャンプを順に押す）";
}

/** Points the route form at reordering `route`, or back at making a new one. */
function setReordering(route: Route | null) {
  reorderingId = route?.id ?? null;
  routeDraft = [];
  renderDraft();
  $("route-editing").hidden = !route;
  $("route-editing-text").textContent = route
    ? `「${route.name}」の順番を直している（いま: ${route.camps.map((c) => CAMP_LABELS[c]).join(" → ")}）。キャンプを新しい順に押す。`
    : "";
  $("route-name-field").hidden = route !== null;
  $("route-form-title").textContent = route ? "ルートの順番を直す" : "ルートを作る";
  $("route-submit").textContent = route ? "順番を保存" : "保存して選ぶ";
}

function renderRoutes(s: Snapshot) {
  const state = { selected: s.route.id, running: s.current?.route_id ?? null };
  // The browser rewrites attributes, so compare what was set, not innerHTML.
  const html = routeListHtml(s.routes, s.route_uses, state);
  const list = $("route-list");
  if (list.dataset.key !== html) {
    list.innerHTML = html;
    list.dataset.key = html;
  }
  // The route went away or became used: the reorder cannot be saved.
  const reordering = s.routes.find((r) => r.id === reorderingId);
  if (reorderingId !== null && (!reordering || routeLocks(reordering, s.route_uses.find((u) => u.route_id === reorderingId), state).reorder)) {
    setReordering(null);
  }
}

window.addEventListener("DOMContentLoaded", async () => {
  installDetailToggle();
  const guide = $<HTMLDialogElement>("guide");
  $("guide-open").addEventListener("click", () => guide.showModal());
  $("guide-close").addEventListener("click", () => guide.close());
  $("camp-buttons").innerHTML = (Object.keys(CAMP_LABELS) as Camp[])
    .map((camp) => `<button type="button" data-camp="${camp}">${CAMP_LABELS[camp]}</button>`)
    .join("");
  $("camp-buttons").addEventListener("click", (e) => {
    const camp = (e.target as HTMLElement).dataset.camp as Camp | undefined;
    if (camp) {
      routeDraft.push(camp);
      renderDraft();
    }
  });
  $("route-clear").addEventListener("click", () => {
    routeDraft = [];
    renderDraft();
  });
  $("route-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    if (reorderingId !== null) {
      if (await call("reorder_route", { routeId: reorderingId, camps: routeDraft })) setReordering(null);
      return;
    }
    await saveThenReset(
      () => call("save_route", { name: $<HTMLInputElement>("route-name").value, camps: routeDraft }),
      () => {
        $<HTMLInputElement>("route-name").value = "";
        routeDraft = [];
        renderDraft();
      },
    );
  });
  $("route-cancel").addEventListener("click", () => setReordering(null));
  installRouteEdit({
    routes: () => latest?.routes ?? [],
    uses: () => latest?.route_uses ?? [],
    state: () => ({ selected: latest?.route.id ?? "", running: latest?.current?.route_id ?? null }),
    call,
    reorder: (route) => {
      setReordering(route);
      $("route-form").scrollIntoView({ behavior: "smooth", block: "start" });
    },
  });

  $("reference-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const form = {
      name: $<HTMLInputElement>("reference-name").value,
      champion: $<HTMLInputElement>("reference-champion").value,
      times: referenceInputs("time").map((i) => i.value),
      starts: referenceInputs("start").map((i) => i.value),
      videoUrl: $<HTMLInputElement>("reference-video-url").value,
      videoAnchor: $<HTMLInputElement>("reference-video-anchor").value,
    };
    if (editingId === null) {
      await saveThenReset(() => call("save_reference", { form }), () => setEditing(null));
    } else if (await call("update_reference", { id: editingId, form })) {
      setEditing(null);
    }
  });
  $("reference-fields").addEventListener("input", showAnchorLabel);
  installCapture({ route: () => latest?.route.camps ?? [], changed: showAnchorLabel });
  $("reference-cancel").addEventListener("click", () => setEditing(null));
  $("edit-reference").addEventListener("click", () => {
    const reference = latest?.references.find((r) => r.id === latest?.reference_id);
    if (!reference) return;
    setEditing(reference);
    $("reference-form").scrollIntoView({ behavior: "smooth", block: "start" });
  });
  $("reference-trial-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const id = $<HTMLSelectElement>("reference-trial").value;
    if (!id) return;
    const name = $<HTMLInputElement>("reference-trial-name");
    await saveThenReset(
      () => call("reference_from_trial", { trialId: Number(id), name: name.value }),
      () => (name.value = ""),
    );
  });

  $("route").addEventListener("change", (e) =>
    call("select_route", { routeId: (e.target as HTMLSelectElement).value }),
  );
  $("trials-enabled").addEventListener("change", (e) =>
    call("set_record_trials", { enabled: (e.target as HTMLInputElement).checked }),
  );
  $("record-enabled").addEventListener("change", (e) =>
    call("set_recording", { enabled: (e.target as HTMLInputElement).checked }),
  );
  $("reference").addEventListener("change", (e) =>
    call("select_reference", { referenceId: (e.target as HTMLSelectElement).value || null }),
  );
  $("delete-reference").addEventListener("click", () => {
    const id = $<HTMLSelectElement>("reference").value;
    if (id) call("delete_reference", { referenceId: id });
  });
  // `toggle` does not bubble, so listen in the capture phase.
  $("history").addEventListener(
    "toggle",
    (e) => {
      const el = e.target as HTMLDetailsElement;
      const id = Number(el.dataset.id);
      if (el.open) openTrials.add(id);
      else openTrials.delete(id);
    },
    true,
  );
  // Opens the trial in the recording review (src/review.ts listens for it),
  // at the own time clicked in its table.
  const review = (detail: ReviewRequest) => window.dispatchEvent(new CustomEvent("review-trial", { detail }));
  $("history").addEventListener("click", (e) => {
    const at = ownVideoRequest(e.target);
    if (at) return review(at);
    const button = (e.target as HTMLElement).closest<HTMLElement>("button[data-review]");
    if (!button) return;
    e.preventDefault(); // inside <summary>: do not toggle the entry
    review({ trialId: Number(button.dataset.review) });
  });
  $("current").addEventListener("click", (e) => {
    const at = ownVideoRequest(e.target);
    if (at) review(at);
  });
  installTrialEdit({
    trial: (id) => latest?.history.find((t) => t.id === id),
    routes: () => latest?.routes ?? [],
    describe: (id) => {
      const t = latest?.history.find((h) => h.id === id);
      return t
        ? [dateTime(t.started_at_ms), t.champion ?? "チャンピオン不明", STATUS_LABELS[t.status], `${keptKills(t)}キャンプ`, `最終撃破 ${clock(lastKill(t))}`].join(" ・ ")
        : "";
    },
    call,
  });
  // Learning which trials have a recording links their own times.
  window.addEventListener("recorded-trials", () => {
    if (latest) render(latest);
  });
  $("stats-champion").addEventListener("change", (e) =>
    setStatsFilter({ champion: parseChampion((e.target as HTMLSelectElement).value) }),
  );
  $("stats-period").addEventListener("change", (e) =>
    setStatsFilter({ period: parsePeriod((e.target as HTMLSelectElement).value) }),
  );
  $("stats-aborted").addEventListener("change", (e) =>
    setStatsFilter({ include_aborted: (e.target as HTMLInputElement).checked }),
  );
  $("split").addEventListener("click", () => call("manual_split"));
  $("undo").addEventListener("click", () => call("undo_split"));

  await listen<Snapshot>("snapshot", (e) => render(e.payload));
  await call("get_snapshot", { utcOffsetMinutes: -new Date().getTimezoneOffset() });
});
