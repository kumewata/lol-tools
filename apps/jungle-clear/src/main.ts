import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// Mirrors the Rust `Snapshot` in src-tauri/src/lib.rs.
type Camp = "blue" | "gromp" | "wolves" | "raptors" | "red" | "krugs" | "scuttle";
type Route = { id: string; name: string; camps: Camp[]; builtin: boolean };
type Reference = {
  id: string;
  route_id: string;
  name: string;
  kills: number[];
  fight_starts: (number | null)[];
};
type SplitRow = {
  camp: Camp;
  kill: number | null;
  segment: number | null;
  hit: number | null;
  travel: number | null;
  fight: number | null;
  ref_kill: number | null;
  ref_segment: number | null;
  ref_travel: number | null;
  ref_fight: number | null;
  segment_delta: number | null;
  total_delta: number | null;
  hit_delta: number | null;
  travel_delta: number | null;
  fight_delta: number | null;
};
type Mark = { kind: "attack_start" | "leave_start"; game_time: number };
type TrialView = {
  id: number;
  route_id: string;
  started_at: number;
  kills: number[];
  hits: (number | null)[];
  status: "in_progress" | "completed" | "aborted";
  marks: Mark[];
  rows: SplitRow[];
};
type Snapshot = {
  connected: boolean;
  game_time: number | null;
  trial_time: number | null;
  routes: Route[];
  route: Route;
  references: Reference[];
  reference_id: string | null;
  current: TrialView | null;
  history: TrialView[];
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
const STATUS_LABELS: Record<TrialView["status"], string> = {
  in_progress: "計測中",
  completed: "完走",
  aborted: "中断",
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

function clock(seconds: number | null): string {
  if (seconds === null) return "--:--.-";
  // Round first so 119.96 reads 2:00.0, not 1:60.0 (which parses back as an error).
  const tenths = Math.round(seconds * 10);
  const m = Math.floor(tenths / 600);
  const s = ((tenths - m * 600) / 10).toFixed(1).padStart(4, "0");
  return `${m}:${s}`;
}

function duration(seconds: number | null): string {
  return seconds === null ? "" : `${seconds.toFixed(1)}秒`;
}

function delta(seconds: number | null): string {
  if (seconds === null) return "";
  const cls = seconds > 0.05 ? "slower" : seconds < -0.05 ? "faster" : "even";
  const sign = seconds > 0 ? "+" : "";
  return `<span class="${cls}">${sign}${seconds.toFixed(1)}</span>`;
}

function escapeHtml(text: string): string {
  const el = document.createElement("span");
  el.textContent = text;
  return el.innerHTML;
}

const NO_DATA = `<span class="no-data">データなし</span>`;

/** A reference-side cell: empty without a reference, "データなし" when the reference has no hits. */
function refCell(row: SplitRow, value: string | null): string {
  if (row.ref_kill === null) return "";
  return value ?? NO_DATA;
}

function splitTable(rows: SplitRow[]): string {
  const body = rows
    .map(
      (r) => `<tr>
        <td>${CAMP_LABELS[r.camp]}</td>
        <td>${r.kill === null ? "" : clock(r.kill)}</td>
        <td class="primary">${delta(r.total_delta)}</td>
        <td class="sub">${delta(r.segment_delta)}</td>
        <td class="sub">${refCell(r, r.travel_delta === null ? null : delta(r.travel_delta))}</td>
        <td class="sub">${refCell(r, r.fight_delta === null ? null : delta(r.fight_delta))}</td>
        <td class="sub">${duration(r.segment)}</td>
        <td class="sub">${duration(r.travel)}</td>
        <td class="sub">${duration(r.fight)}</td>
        <td class="sub">${refCell(r, r.hit_delta === null ? null : delta(r.hit_delta))}</td>
        <td class="sub">${duration(r.ref_segment)}</td>
        <td class="sub">${refCell(r, r.ref_travel === null ? null : `${duration(r.ref_travel)} / ${duration(r.ref_fight)}`)}</td>
      </tr>`,
    )
    .join("");
  return `<table>
    <thead><tr>
      <th>キャンプ</th>
      <th>撃破</th>
      <th class="primary" title="このキャンプを倒した時点で、お手本より何秒遅れているか（＋が遅れ）">累計差</th>
      <th title="この区間で累計差がいくら増えたか（＋なら遅れが広がった）">区間の増減</th>
      <th title="移動がお手本より何秒長いか。移動差 + 戦闘差 = 区間の増減">移動差</th>
      <th title="戦闘がお手本より何秒長いか。移動差 + 戦闘差 = 区間の増減">戦闘差</th>
      <th>区間</th>
      <th title="前の撃破（1 つ目はキャンプの出現）から、このキャンプで被弾し始めるまで（録画で殴り始めの印を打った試行は印まで）">移動</th>
      <th title="被弾し始めて（印があれば殴り始めて）から撃破まで。移動 + 戦闘 = 区間">戦闘</th>
      <th title="殴り始めた（印がなければ被弾し始めた）時点で、お手本の殴り始めより何秒遅れているか（＋が遅れ）">殴り始めの累計差</th>
      <th>お手本区間</th>
      <th title="お手本の移動 / 戦闘">お手本 移動/戦闘</th>
    </tr></thead>
    <tbody>${body}</tbody>
  </table>`;
}

/** The latest cumulative delta; at the route's last camp it is the overall time difference. */
function deltaSummary(trial: TrialView): string {
  let i = trial.rows.length - 1;
  while (i >= 0 && trial.rows[i].total_delta === null) i--;
  if (i < 0) return "";
  const label = i === trial.rows.length - 1 ? "総合差" : `${CAMP_LABELS[trial.rows[i].camp]}まで`;
  return `${label} ${delta(trial.rows[i].total_delta)}`;
}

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
    `最終撃破 ${clock(lastKill(t))}`,
    last == null ? null : `総合差 ${last > 0 ? "+" : ""}${last.toFixed(1)}`,
    `殴り始めの印 ${attacks}/${t.kills.length}`,
  ]
    .filter(Boolean)
    .join(" ・ ");
}

let renderedRouteId: string | null = null;
let latest: Snapshot | null = null;
/** The reference the input form overwrites; null while it adds a new one. */
let editingId: string | null = null;

const referenceInputs = (name: "time" | "start") => [
  ...$("reference-fields").querySelectorAll<HTMLInputElement>(`input[name="${name}"]`),
];

function setEditing(reference: Reference | null) {
  editingId = reference?.id ?? null;
  $<HTMLInputElement>("reference-name").value = reference?.name ?? "";
  referenceInputs("time").forEach((input, i) => {
    input.value = reference ? clock(reference.kills[i]) : "";
  });
  referenceInputs("start").forEach((input, i) => {
    const start = reference?.fight_starts[i];
    input.value = start == null ? "" : clock(start);
  });
  $("reference-editing").hidden = !reference;
  $("reference-editing-text").textContent = reference ? `「${reference.name}」を編集中` : "";
  $("reference-submit").textContent = reference ? "上書きして選ぶ" : "保存して選ぶ";
}
/** History entries the user expanded; the list is rebuilt on every snapshot. */
const openTrials = new Set<number>();

function render(s: Snapshot) {
  latest = s;
  $("status").textContent = s.connected ? "接続中" : "ゲーム待ち";
  $("status").classList.toggle("connected", s.connected);
  $("clock").textContent = clock(s.trial_time);

  setOptions($("route"), s.routes.map((r) => [r.id, r.name]), s.route.id);
  setOptions(
    $("reference"),
    [["", "なし"], ...s.references.map((r): [string, string] => [r.id, r.name])],
    s.reference_id ?? "",
  );
  $<HTMLButtonElement>("delete-reference").disabled = s.reference_id === null;
  $<HTMLButtonElement>("edit-reference").disabled = s.reference_id === null;

  const current = s.current;
  $("trial-title").innerHTML = current
    ? `現在の試行（${STATUS_LABELS[current.status]}、${current.kills.length}/${s.route.camps.length}） ${deltaSummary(current)}`
    : "現在の試行";
  $("current").innerHTML = splitTable(
    current?.rows ??
      s.route.camps.map((camp) => ({
        camp,
        kill: null,
        segment: null,
        hit: null,
        travel: null,
        fight: null,
        ref_kill: null,
        ref_segment: null,
        ref_travel: null,
        ref_fight: null,
        segment_delta: null,
        total_delta: null,
        hit_delta: null,
        travel_delta: null,
        fight_delta: null,
      })),
  );

  $("history").innerHTML = s.history.length
    ? s.history
        .map(
          (t) => `<details data-id="${t.id}"${openTrials.has(t.id) ? " open" : ""}>
            <summary>${[STATUS_LABELS[t.status], `${t.kills.length}キャンプ`, `最終撃破 ${clock(lastKill(t))}`, deltaSummary(t)].filter(Boolean).join(" ・ ")}</summary>
            ${splitTable(t.rows)}
          </details>`,
        )
        .join("")
    : `<p class="hint">まだ記録がない。</p>`;

  const completed = s.history.filter((t) => t.status === "completed");
  const fromTrial = $<HTMLSelectElement>("reference-trial");
  setOptions(
    fromTrial,
    [
      ["", "試行を選ぶ"],
      ...completed.map((t): [string, string] => [String(t.id), trialLabel(t)]),
    ],
    completed.some((t) => String(t.id) === fromTrial.value) ? fromTrial.value : "",
  );

  if (renderedRouteId !== s.route.id) {
    renderedRouteId = s.route.id;
    $("reference-fields").innerHTML = s.route.camps
      .map(
        (camp) => `<fieldset>
          <legend>${CAMP_LABELS[camp]}</legend>
          <label>撃破 <input name="time" placeholder="1:42.3" required /></label>
          <label>殴り始め <input name="start" placeholder="任意" /></label>
        </fieldset>`,
      )
      .join("");
  }
  // Switching routes or deleting the reference ends the edit.
  if (editingId !== null && !s.references.some((r) => r.id === editingId)) setEditing(null);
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

function renderDraft() {
  $("route-draft").textContent = routeDraft.length
    ? routeDraft.map((c) => CAMP_LABELS[c]).join(" → ")
    : "（キャンプを順に押す）";
}

window.addEventListener("DOMContentLoaded", async () => {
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
    await call("save_route", { name: $<HTMLInputElement>("route-name").value, camps: routeDraft });
    routeDraft = [];
    renderDraft();
  });

  $("reference-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const args = {
      name: $<HTMLInputElement>("reference-name").value,
      times: referenceInputs("time").map((i) => i.value),
      starts: referenceInputs("start").map((i) => i.value),
    };
    if (editingId === null) {
      await call("save_reference", args);
    } else if (await call("update_reference", { id: editingId, ...args })) {
      setEditing(null);
    }
  });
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
    await call("reference_from_trial", {
      trialId: Number(id),
      name: $<HTMLInputElement>("reference-trial-name").value,
    });
  });

  $("route").addEventListener("change", (e) =>
    call("select_route", { routeId: (e.target as HTMLSelectElement).value }),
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
  $("split").addEventListener("click", () => call("manual_split"));
  $("undo").addEventListener("click", () => call("undo_split"));

  await listen<Snapshot>("snapshot", (e) => render(e.payload));
  await call("get_snapshot");
});
