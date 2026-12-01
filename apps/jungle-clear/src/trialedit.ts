import { type Camp, CAMP_LABELS, escapeHtml } from "./splits.ts";

// Deleting a trial and moving it to another route, from the trial history.
// Both ask first in a dialog: neither can be undone from the app.

type Route = { id: string; name: string; camps: Camp[] };
/** What this needs of a history entry (the Rust `TrialView`). */
export type EditableTrial = { id: number; route_id: string; kills: number[]; movable_to: string[] };

/**
 * The camp each kill is filed under before and after a move, in kill order:
 * kill `i` stays kill `i` and takes the new route's camp `i`. `from` is null
 * where the old route is unknown.
 */
export function campRenames(kills: number, from: Camp[], to: Camp[]): { from: Camp | null; to: Camp }[] {
  return to.slice(0, kills).map((camp, i) => ({ from: from[i] ?? null, to: camp }));
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

type Options = {
  trial: (id: number) => EditableTrial | undefined;
  routes: () => Route[];
  /** One line naming the trial: when, who, how far. */
  describe: (id: number) => string;
  /** Runs a command; the snapshot it returns is rendered. */
  call: (command: string, args: Record<string, unknown>) => Promise<boolean>;
};

let pending: { action: "delete" | "reroute"; trial: EditableTrial } | null = null;

function routeName(routes: Route[], id: string): string {
  return routes.find((r) => r.id === id)?.name ?? id;
}

function renderPreview(opts: Options) {
  if (pending?.action !== "reroute") return;
  const routes = opts.routes();
  const to = routes.find((r) => r.id === $<HTMLSelectElement>("trial-dialog-route").value);
  $<HTMLButtonElement>("trial-dialog-ok").disabled = !to;
  if (!to) {
    $("trial-dialog-preview").innerHTML = `<p class="hint">付け替えられるルートがない。撃破や印が新しいルートのキャンプに収まり、完走した試行ならキャンプ数が同じルートだけを選べる。</p>`;
    return;
  }
  const from = routes.find((r) => r.id === pending!.trial.route_id)?.camps ?? [];
  const items = campRenames(pending.trial.kills.length, from, to.camps)
    .map(
      (c, i) =>
        `<li>${i + 1} つ目の撃破: ${c.from ? CAMP_LABELS[c.from] : "?"} → <strong>${CAMP_LABELS[c.to]}</strong></li>`,
    )
    .join("");
  $("trial-dialog-preview").innerHTML = `<ul class="renames">${items}</ul>`;
}

function open(opts: Options, action: "delete" | "reroute", id: number) {
  const trial = opts.trial(id);
  if (!trial) return;
  pending = { action, trial };
  const routes = opts.routes();
  const from = routeName(routes, trial.route_id);
  $("trial-dialog-title").textContent = action === "delete" ? "この試行を消しますか" : "この試行のルートを付け替えますか";
  $("trial-dialog-what").textContent = `${opts.describe(id)}（${from}）`;
  $("trial-dialog-route-field").hidden = action !== "reroute";
  $("trial-dialog-preview").innerHTML = "";
  const ok = $<HTMLButtonElement>("trial-dialog-ok");
  ok.disabled = false;
  ok.className = action === "delete" ? "danger" : "primary";
  if (action === "delete") {
    $("trial-dialog-note").textContent =
      "この試行が「これまでの試行」と集計から消えます。録画ファイルと、この試行から作ったお手本は残ります。元に戻せません。";
    ok.textContent = "消す";
  } else {
    const select = $<HTMLSelectElement>("trial-dialog-route");
    select.innerHTML = trial.movable_to
      .map((r) => `<option value="${escapeHtml(r)}">${escapeHtml(routeName(routes, r))}</option>`)
      .join("");
    $("trial-dialog-note").textContent =
      "撃破の順番はそのままで、キャンプ名を新しいルートの順に振り直します。録画の印と殴り始めも順番どおりに付いていきます。区間、お手本との差、集計は新しいルートで計算し直し、この試行は新しいルートの「これまでの試行」に移ります。元のルートへは同じ操作で戻せます。";
    ok.textContent = "付け替える";
    renderPreview(opts);
  }
  $<HTMLDialogElement>("trial-dialog").showModal();
}

async function confirm(opts: Options) {
  const dialog = $<HTMLDialogElement>("trial-dialog");
  if (!pending) return dialog.close();
  const { action, trial } = pending;
  dialog.close();
  const done =
    action === "delete"
      ? await opts.call("delete_trial", { trialId: trial.id })
      : await opts.call("reroute_trial", { trialId: trial.id, routeId: $<HTMLSelectElement>("trial-dialog-route").value });
  // The recording review lists trials of every route; src/review.ts reloads them.
  if (done) window.dispatchEvent(new CustomEvent("trials-changed", { detail: { trialId: trial.id, deleted: action === "delete" } }));
}

/** Wires the history's "ルートを変える" and "消す" buttons to the dialog. */
export function installTrialEdit(opts: Options) {
  $("history").addEventListener("click", (e) => {
    const button = (e.target as HTMLElement).closest<HTMLElement>("button[data-edit-trial]");
    if (!button) return;
    e.preventDefault(); // inside <summary>: do not toggle the entry
    open(opts, button.dataset.editTrial as "delete" | "reroute", Number(button.dataset.trial));
  });
  $("trial-dialog-route").addEventListener("change", () => renderPreview(opts));
  $("trial-dialog-cancel").addEventListener("click", () => $<HTMLDialogElement>("trial-dialog").close());
  $("trial-dialog-ok").addEventListener("click", () => void confirm(opts));
  $("trial-dialog").addEventListener("close", () => {
    pending = null;
  });
}
