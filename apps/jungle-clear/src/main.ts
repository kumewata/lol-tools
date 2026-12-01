import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import {
  type Breakdown,
  type Camp,
  type Loss,
  type SplitRow,
  type StartSource,
  type Status,
  CAMP_LABELS,
  STATUS_LABELS,
  clock,
  dateTime,
  deltaSummary,
  escapeHtml,
  installDetailToggle,
  routeRows,
  signed,
  splitTable,
} from "./splits";
import { refVideoOption, setReference } from "./refplayer";
import { anchorLabel, parseClock, videoClock } from "./refvideo";
import { installCapture, resetCapture } from "./captureui";
import { installTrialEdit } from "./trialedit";
import { saveThenReset } from "./form";
import { errorMessage } from "./errors";
import { deleteNote, referenceListHtml } from "./referenceedit";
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
import {
  type Trend,
  type TrendFilter,
  countOptions,
  includeSwitch,
  segmentTable,
  trendChart,
  trendNote,
  trendTiles,
  trialTable,
} from "./trend";

// Mirrors the Rust `Snapshot` in src-tauri/src/lib.rs.
type Reference = {
  id: string;
  route_id: string;
  name: string;
  kills: number[];
  fight_starts: (number | null)[];
  /** Where each fight start came from; empty for references saved before it was kept. */
  fight_start_sources?: (StartSource | null)[];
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
  /** Left out of the stats and the trend by hand. */
  excluded: boolean;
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
  trend_filter: TrendFilter;
  trend: Trend;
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
    last == null ? null : `総合差 ${signed(last)}`,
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
  return `<span class="gap" title="キャンプが湧く前（0:55、グロンプは 1:07）の撃破 ${t.ignored_kills} 件は、ショップの返金などを撃破と誤検出したもの。その撃破から先は表と集計に入れない">誤検出を除外</span>`;
}

/** The "集計外" mark in a history entry's summary; the switch is inside the entry. */
function excludedBadge(t: TrialView): string {
  return t.excluded ? ` <span class="excluded-badge" title="推移と集計に入れていない">集計外</span>` : "";
}

/** The "集計に入れる" switch above a finished trial's table in the history. */
function includeRow(t: TrialView): string {
  if (t.status === "in_progress") return "";
  return `<div class="include-row">${includeSwitch(t.id, t.excluded, { text: "集計に入れる" })}</div>`;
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
  $("reference-editing-text").textContent = reference ? `「${reference.name}」を直している` : "";
  $("reference-form-title").textContent = reference ? "お手本を直す" : "お手本を作る";
  $("reference-submit").textContent = reference ? "上書きして選ぶ" : "保存して選ぶ";
}
/** Names the moment the video field wants, from the first camp's typed fight start. */
function showAnchorLabel() {
  const first = referenceInputs("start")[0];
  const camp = latest?.route.camps[0];
  const typed = [...referenceInputs("time"), ...referenceInputs("start")].some((i) => i.value.trim() !== "");
  $("reference-video-anchor-label").textContent = anchorLabel(
    first ? parseClock(first.value) : null,
    camp,
    camp ? CAMP_LABELS[camp] : "",
    typed,
  );
}

/** 「はじめに」 in place of the current trial on first use (DESIGN.md「節の並び」). */
const FIRST_RUN = `<div class="first-run">
  <p><strong>はじめに</strong>　練習ツールでゲームを始めると記録が始まる。お手本を作ると、お手本との差が出る。</p>
  <a class="button primary" href="#reference-form-title">お手本を作る</a>
</div>`;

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
        ? "記録オフ"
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
  renderReferences(s);
  const selected = s.references.find((r) => r.id === s.reference_id) ?? null;
  setReference(selected, s.routes.find((r) => r.id === selected?.route_id)?.camps[0]);
  const refVideo = refVideoOption();

  const current = s.current;
  $("trial-title").innerHTML = current
    ? `現在の試行（${STATUS_LABELS[current.status]}、${keptKills(current)}/${s.route.camps.length}） <span class="current-delta">${deltaSummary(current.rows)}</span>`
    : trialsOff
      ? "現在の試行（記録オフ）"
      : "現在の試行";
  const paused = trialsOff
    ? "記録オフ：試行は保存しない。録画もしない。"
    : s.awaiting_reset
      ? "記録オン：次のリセットから記録する。いまの試行は記録を始める前に始まったので、保存しない。"
      : null;
  // The first time (no trial and no reference on this route) the place of the
  // current trial says what to do first; it goes as soon as a trial starts.
  const firstRun = !paused && current === null && s.history.length === 0 && s.references.length === 0;
  // The split buttons do nothing without a trial; on first use they would
  // only crowd the one thing to do next.
  $("current-actions").hidden = firstRun;
  $("current").innerHTML = paused
    ? `<p class="trials-paused">${paused}</p>`
    : firstRun
      ? FIRST_RUN
      : splitTable(current?.rows ?? routeRows(s.route.camps, selected), {
          loss: current?.loss,
          breakdown: current?.breakdown,
          refVideo,
          ownVideo: current ? ownVideo(current) : undefined,
        });

  const historyHtml = s.history.length
    ? s.history
        .map((t) => {
          const finished = t.status !== "in_progress";
          const lacks = finished && lacksRecording(t.id);
          const review =
            finished && !lacks
              ? `<button type="button" class="link" data-review="${t.id}" title="この試行を「録画で見直す」で開く">録画で見る</button>`
              : "";
          // The actions sit in the line above 800px; at 800 and below they
          // fold into a "…" menu (a popover) so the line does not wrap.
          return `<details data-id="${t.id}"${openTrials.has(t.id) ? " open" : ""}${t.excluded ? ` class="excluded"` : ""}>
            <summary>${[dateTime(t.started_at_ms), escapeHtml(t.champion ?? "チャンピオン不明"), STATUS_LABELS[t.status], t.status === "completed" ? "" : `${keptKills(t)} キャンプ`, `最終撃破 ${clock(lastKill(t))}`, deltaSummary(t.rows), earlyKillNote(t)].filter(Boolean).join(" ・ ")}${
              lacks ? ` <span class="no-recording" title="この試行に結び付いた録画が、録画のフォルダに見つからない">録画なし</span>` : ""
            }${excludedBadge(t)}<button type="button" class="link row-menu-toggle" data-row-menu="trial-menu-${t.id}" style="anchor-name: --trial-menu-${t.id}" aria-label="この試行の操作" aria-haspopup="menu" aria-expanded="false" title="この試行の操作">…</button><span class="row-menu" id="trial-menu-${t.id}" style="position-anchor: --trial-menu-${t.id}" popover><span class="row-menu-title">${[dateTime(t.started_at_ms), escapeHtml(t.champion ?? "チャンピオン不明"), STATUS_LABELS[t.status]].join(" ・ ")}</span>${review}<button type="button" class="link" data-edit-trial="reroute" data-trial="${t.id}" title="別のルートで走った試行を、そのルートの試行にする">ルートを変える</button><button type="button" class="link danger" data-edit-trial="delete" data-trial="${t.id}" title="この試行を表と集計から消す">消す</button></span></summary>
            ${includeRow(t)}${splitTable(t.rows, { loss: t.loss, breakdown: t.breakdown, refVideo, ownVideo: ownVideo(t) })}
          </details>`;
        })
        .join("")
    : `<p class="hint">まだ試行がない。練習ツールでフルクリアすると、ここにたまる。</p>`;
  // Snapshots come several times a second while connected: rewriting the
  // same list would close an open "…" menu and lose the focus.
  const historyEl = $("history");
  if (historyEl.dataset.key !== historyHtml) {
    historyEl.innerHTML = historyHtml;
    historyEl.dataset.key = historyHtml;
  }

  renderStats(s);
  renderTrend(s);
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

/** Whether the trend's trial table is unfolded; the table is rebuilt when the trend changes. */
let trendTrialsOpen = false;

function renderTrend(s: Snapshot) {
  const trend = s.trend;
  const filter = s.trend_filter;
  setOptions($("trend-route"), s.routes.map((r) => [r.id, r.name]), trend.route_id);
  setOptions($("trend-champion"), championOptions(trend, filter.champion), championValue(filter.champion));
  setOptions($("trend-n"), countOptions(filter.n), String(filter.n));
  setOptions(
    $("trend-reference"),
    trend.references.map((r): [string, string] => [r.id, r.champion ? `${r.name}（${r.champion}）` : r.name]),
    trend.reference_id ?? "",
  );
  $("trend-reference-field").hidden = trend.references.length === 0;
  const camps = s.routes.find((r) => r.id === trend.route_id)?.camps ?? [];
  const body = $("trend-body");
  // The chart is drawn at the section's width; a snapshot arrives 4 times a
  // second, so the HTML is replaced only when it changes.
  const width = Math.max(body.clientWidth, 280);
  const inHistory = (id: number) => s.history.some((t) => t.id === id);
  const html =
    trend.trials.length === 0
      ? `<p class="hint">${
          filter.champion === "all"
            ? "このルートで完走した試行がまだない（練習ツールでフルクリアすると出る）。"
            : "このルートとチャンピオンで完走した試行がまだない（チャンピオンを「すべて」にすると、ほかの試行も出る）。"
        }</p>`
      : `${trendTiles(trend)}${trendNote(trend, filter.n)}<div class="trend-chart-box">${trendChart(trend, width)}</div>${
          trend.counted ? `<p class="legend">横は回、縦はクリアタイム。点を押すと試行を開く。</p>` : ""
        }${segmentTable(trend, camps)}${trialTable(trend, camps, inHistory, trendTrialsOpen)}`;
  if (body.dataset.key !== html) {
    body.innerHTML = html;
    body.dataset.key = html;
  }
}

/**
 * Handles a change of a "集計に入れる" switch. It can be undone, so it asks
 * nothing; unchecked leaves the trial out of the stats and the trend.
 */
function onIncludeChange(e: Event) {
  const box = e.target as HTMLInputElement;
  if (box.dataset.include === undefined) return;
  void call("set_trial_excluded", { trialId: Number(box.dataset.include), excluded: !box.checked });
}

/** Saves the trend filter with one field changed. */
function setTrendFilter(change: Partial<TrendFilter>) {
  if (latest) void call("set_trend_filter", { filter: { ...latest.trend_filter, ...change } });
}

/**
 * Opens a trial picked on the trend: in the trial history when it is listed
 * there, else in the recording review.
 */
function gotoTrial(id: number) {
  const entry = $("history").querySelector<HTMLDetailsElement>(`details[data-id="${id}"]`);
  if (entry) {
    entry.open = true;
    entry.scrollIntoView({ behavior: "smooth", block: "start" });
    return;
  }
  window.dispatchEvent(new CustomEvent("review-trial", { detail: { trialId: id } satisfies ReviewRequest }));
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
  const failed = text === "録画できない";
  status.classList.toggle("failed", failed);
  // The reason is written out next to the pill, not only in the tooltip.
  const reason = $("record-reason");
  reason.textContent = failed ? (r.error ?? "") : "";
  reason.hidden = !failed;
}

/** Saves the stats filter with one field changed. */
function setStatsFilter(change: Partial<StatsFilter>) {
  if (latest) void call("set_stats_filter", { filter: { ...latest.stats_filter, ...change } });
}

/** Where the focus was when each error band opened, to go back to on 閉じる. */
const focusBeforeError = new WeakMap<HTMLElement, HTMLElement>();

/**
 * Runs a command and renders its snapshot. Returns whether it succeeded.
 * A failure is said in the band `errorAt` (next to the form that was used,
 * DESIGN.md「エラー」), or in the page's band under the header.
 */
async function call(command: string, args: Record<string, unknown> = {}, errorAt = "error"): Promise<boolean> {
  const band = $(errorAt);
  try {
    render(await invoke<Snapshot>(command, args));
    band.hidden = true;
    if (errorAt !== "error") $("error").hidden = true;
    return true;
  } catch (err) {
    band.querySelector(".error-text")!.textContent = errorMessage(command, err);
    if (document.activeElement instanceof HTMLElement && document.activeElement !== document.body) {
      focusBeforeError.set(band, document.activeElement);
    }
    band.hidden = false;
    if (errorAt !== "error") band.scrollIntoView({ block: "nearest" });
    return false;
  }
}

/** 閉じる on any error band: hide it and put the focus back where it was. */
function installErrorClose() {
  document.addEventListener("click", (e) => {
    const close = (e.target as HTMLElement).closest(".error-close");
    const band = close?.closest<HTMLElement>(".error-band");
    if (!band) return;
    band.hidden = true;
    const back = focusBeforeError.get(band);
    (back && back.isConnected ? back : $("group-now")).focus();
  });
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

function renderReferences(s: Snapshot) {
  const html = referenceListHtml(s.references, s.reference_id);
  const list = $("reference-list");
  if (list.dataset.key !== html) {
    list.innerHTML = html;
    list.dataset.key = html;
  }
  list.hidden = s.references.length === 0;
  $("reference-list-empty").hidden = s.references.length > 0;
}

/** The reference the delete dialog asks about. */
let deletingReference: string | null = null;

function openReferenceDelete(id: string) {
  const reference = latest?.references.find((r) => r.id === id);
  if (!reference) return;
  deletingReference = id;
  $("reference-dialog-what").textContent = reference.champion ? `${reference.name}（${reference.champion}）` : reference.name;
  $("reference-dialog-note").textContent = deleteNote(latest?.reference_id === id);
  $<HTMLDialogElement>("reference-dialog").showModal();
  // Deleting starts on キャンセル (DESIGN.md「ダイアログ」).
  $<HTMLButtonElement>("reference-dialog-cancel").focus();
}

function installReferenceEdit() {
  $("reference-list").addEventListener("click", (e) => {
    const button = (e.target as HTMLElement).closest<HTMLButtonElement>("button[data-reference-edit]");
    const id = button?.dataset.reference;
    if (!button || !id) return;
    if (button.dataset.referenceEdit === "delete") return openReferenceDelete(id);
    const reference = latest?.references.find((r) => r.id === id);
    if (!reference) return;
    setEditing(reference);
    // The heading, then which reference and キャンセル, below the sticky header.
    $("reference-form-title").scrollIntoView({ behavior: "smooth", block: "start" });
  });
  const dialog = $<HTMLDialogElement>("reference-dialog");
  $("reference-dialog-cancel").addEventListener("click", () => dialog.close());
  $("reference-dialog-ok").addEventListener("click", async () => {
    const id = deletingReference;
    dialog.close();
    deletingReference = null;
    if (!id) return;
    await call("delete_reference", { referenceId: id });
    // The deleted row is gone with the focus on it: go to the list's first
    // button, or to お手本を作る when the list is empty.
    const next = $("reference-list").querySelector<HTMLButtonElement>("button");
    (next ?? $("reference-form-title")).focus();
  });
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
  installErrorClose();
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
      if (await call("reorder_route", { routeId: reorderingId, camps: routeDraft }, "route-form-error")) setReordering(null);
      return;
    }
    await saveThenReset(
      () => call("save_route", { name: $<HTMLInputElement>("route-name").value, camps: routeDraft }, "route-form-error"),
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
      $("route-form-title").scrollIntoView({ behavior: "smooth", block: "start" });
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
      await saveThenReset(() => call("save_reference", { form }, "reference-form-error"), () => setEditing(null));
    } else if (await call("update_reference", { id: editingId, form }, "reference-form-error")) {
      setEditing(null);
    }
  });
  $("reference-fields").addEventListener("input", showAnchorLabel);
  installCapture({ route: () => latest?.route.camps ?? [], changed: showAnchorLabel });
  $("reference-cancel").addEventListener("click", () => setEditing(null));
  installReferenceEdit();
  $("reference-trial-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const id = $<HTMLSelectElement>("reference-trial").value;
    if (!id) return;
    const name = $<HTMLInputElement>("reference-trial-name");
    await saveThenReset(
      () => call("reference_from_trial", { trialId: Number(id), name: name.value }, "reference-trial-form-error"),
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
  // `toggle` does not bubble, so listen in the capture phase.
  $("history").addEventListener(
    "toggle",
    (e) => {
      const el = e.target as HTMLDetailsElement;
      // Only the trial entries; the "…" menus and nested folds fire toggle too.
      if (!(el instanceof HTMLDetailsElement) || !el.dataset.id) return;
      const id = Number(el.dataset.id);
      if (el.open) openTrials.add(id);
      else openTrials.delete(id);
    },
    true,
  );
  // Opens the trial in the recording review (src/review.ts listens for it),
  // at the own time clicked in its table.
  const review = (detail: ReviewRequest) => window.dispatchEvent(new CustomEvent("review-trial", { detail }));
  $("history").addEventListener("change", onIncludeChange);
  // The "…" menu of a history entry (800px and below): open it without
  // toggling the entry, and close it once one of its actions is chosen.
  // A press outside an open "…" menu only closes the menu: the click that
  // follows must not also open the trial under the pointer (Kiba's Windows
  // check of e5b44f5). Light dismiss closes the menu on pointerdown.
  let swallowClick = false;
  document.addEventListener(
    "pointerdown",
    (e) => {
      const open = document.querySelector(".row-menu:popover-open");
      const target = e.target as HTMLElement;
      swallowClick = !!open && !open.contains(target) && !target.closest("button[data-row-menu]") && !!target.closest("summary");
    },
    true,
  );
  document.addEventListener(
    "click",
    (e) => {
      if (!swallowClick) return;
      swallowClick = false;
      e.preventDefault();
      e.stopPropagation();
    },
    true,
  );
  // Pressing "…" while its menu is open closes it on pointerdown (light
  // dismiss); remember that, so the click does not open it again.
  $("history").addEventListener(
    "pointerdown",
    (e) => {
      const toggle = (e.target as HTMLElement).closest<HTMLElement>("button[data-row-menu]");
      if (toggle) toggle.dataset.wasOpen = String(!!document.getElementById(toggle.dataset.rowMenu!)?.matches(":popover-open"));
    },
    true,
  );
  // `toggle` does not bubble: keep "…"'s aria-expanded in step with its menu.
  $("history").addEventListener(
    "toggle",
    (e) => {
      const menu = e.target as HTMLElement;
      if (!menu.classList?.contains("row-menu")) return;
      const open = menu.matches(":popover-open");
      $("history").querySelector(`button[data-row-menu="${menu.id}"]`)?.setAttribute("aria-expanded", String(open));
    },
    true,
  );
  $("history").addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    const toggle = target.closest<HTMLElement>("button[data-row-menu]");
    if (toggle) {
      e.preventDefault();
      const wasOpen = toggle.dataset.wasOpen === "true";
      delete toggle.dataset.wasOpen;
      if (!wasOpen) document.getElementById(toggle.dataset.rowMenu!)?.togglePopover();
      return;
    }
    const menu = target.closest<HTMLElement>(".row-menu");
    if (menu && target.closest("button") && menu.matches(":popover-open")) menu.hidePopover();
  });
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
        ? [dateTime(t.started_at_ms), t.champion ?? "チャンピオン不明", STATUS_LABELS[t.status], `${keptKills(t)} キャンプ`, `最終撃破 ${clock(lastKill(t))}`].join(" ・ ")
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
  $("trend-route").addEventListener("change", (e) =>
    // A new route has its own references: let the reference fall back.
    setTrendFilter({ route: (e.target as HTMLSelectElement).value, reference: null }),
  );
  $("trend-champion").addEventListener("change", (e) =>
    setTrendFilter({ champion: parseChampion((e.target as HTMLSelectElement).value) }),
  );
  $("trend-n").addEventListener("change", (e) => setTrendFilter({ n: Number((e.target as HTMLSelectElement).value) }));
  $("trend-reference").addEventListener("change", (e) =>
    setTrendFilter({ reference: (e.target as HTMLSelectElement).value || null }),
  );
  const trendBody = $("trend-body");
  trendBody.addEventListener("change", onIncludeChange);
  trendBody.addEventListener("click", (e) => {
    const target = (e.target as Element).closest<Element>("[data-trial], [data-goto]");
    const id = target?.getAttribute("data-goto") ?? target?.getAttribute("data-trial");
    if (id) gotoTrial(Number(id));
  });
  trendBody.addEventListener("keydown", (e) => {
    const point = (e.target as Element).closest<Element>("g[data-trial]");
    if (point && (e.key === "Enter" || e.key === " ")) {
      e.preventDefault();
      gotoTrial(Number(point.getAttribute("data-trial")));
    }
  });
  trendBody.addEventListener(
    "toggle",
    (e) => {
      const el = e.target as HTMLDetailsElement;
      if (el.classList.contains("trend-trials")) trendTrialsOpen = el.open;
    },
    true,
  );
  // The chart is drawn at the section's width.
  let resizeTimer: number | undefined;
  window.addEventListener("resize", () => {
    clearTimeout(resizeTimer);
    resizeTimer = window.setTimeout(() => latest && renderTrend(latest), 100);
  });
  $("split").addEventListener("click", () => call("manual_split"));
  $("undo").addEventListener("click", () => call("undo_split"));

  await listen<Snapshot>("snapshot", (e) => render(e.payload));
  await call("get_snapshot", { utcOffsetMinutes: -new Date().getTimezoneOffset() });
});
