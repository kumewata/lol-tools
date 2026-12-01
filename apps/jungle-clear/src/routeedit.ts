import { type Camp, CAMP_LABELS, escapeHtml } from "./splits.ts";

// The route list: renaming, reordering and deleting user-made routes.
// Trials and references keep kills by camp index, so the backend refuses
// to reorder or delete a route they use; this shows why before asking.

export type Route = { id: string; name: string; camps: Camp[]; builtin: boolean };
/** What uses a user-made route (the Rust `RouteUse`). */
export type RouteUse = { route_id: string; trials: number; references: string[] };

/** "試行 3 件、お手本「A」", or "" when nothing uses the route. */
export function describeUse(use: RouteUse): string {
  return [
    use.trials > 0 ? `試行 ${use.trials} 件` : null,
    use.references.length ? `お手本${use.references.map((n) => `「${n}」`).join("")}` : null,
  ]
    .filter(Boolean)
    .join("、");
}

/**
 * Why a route cannot be reordered or deleted, null where it can. A delete
 * that would take trials with it is allowed, but `deleteTrials` counts them.
 */
export function routeLocks(
  route: Route,
  use: RouteUse | undefined,
  state: { selected: string; running: string | null },
): { reorder: string | null; delete: string | null; deleteTrials: number } {
  // Said to the user (in the button's tooltip and the delete dialog), so in
  // the polite form (DESIGN.md「文言」).
  if (route.builtin || !use) {
    const fixed = "組み込みのルートは変えられません。";
    return { reorder: fixed, delete: fixed, deleteTrials: 0 };
  }
  const used = describeUse(use);
  const running = state.running === route.id;
  const reorder = running
    ? "いま走っている試行のルートです。別のルートを選んでから直してください。"
    : used
      ? `${used}が使っているので、順番は直せません（名前は変えられます）。`
      : null;
  const remove =
    state.selected === route.id || running
      ? "いま選んでいるルートです。別のルートを選んでから消してください。"
      : use.references.length
        ? `お手本${use.references.map((n) => `「${n}」`).join("")}が使っているので消せません。お手本を先に消すか、別のルートで作り直してください。`
        : null;
  return { reorder, delete: remove, deleteTrials: use.trials };
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

type Options = {
  routes: () => Route[];
  uses: () => RouteUse[];
  /** The selected route and the running trial's route. */
  state: () => { selected: string; running: string | null };
  /** Runs a command; the snapshot it returns is rendered. */
  call: (command: string, args: Record<string, unknown>) => Promise<boolean>;
  /** Starts reordering `route` in the route form. */
  reorder: (route: Route) => void;
};

const campLine = (camps: Camp[]) => camps.map((c) => CAMP_LABELS[c]).join(" → ");
/** The same in the list, where a camp name never breaks in the middle (赤バ／フ). */
const campLineHtml = (camps: Camp[]) => camps.map((c) => `<span class="nowrap">${CAMP_LABELS[c]}</span>`).join(" → ");

/** The route list's items, with the buttons each route allows. */
export function routeListHtml(routes: Route[], uses: RouteUse[], state: { selected: string; running: string | null }): string {
  return routes
    .map((r) => {
      const use = uses.find((u) => u.route_id === r.id);
      const locks = routeLocks(r, use, state);
      const used = use ? describeUse(use) : "";
      const info = r.builtin ? "組み込み" : used ? `使っている: ${used}` : "未使用";
      const buttons = r.builtin
        ? ""
        : `<span class="row-actions"><button type="button" class="link" data-route-edit="rename" data-route="${escapeHtml(r.id)}" title="名前はいつでも変えられる">名前を変える</button>` +
          `<button type="button" class="link" data-route-edit="reorder" data-route="${escapeHtml(r.id)}"${locks.reorder ? ` disabled title="${escapeHtml(locks.reorder)}"` : ` title="キャンプの順番を作り直す"`}>順番を直す</button>` +
          `<button type="button" class="link danger" data-route-edit="delete" data-route="${escapeHtml(r.id)}"${locks.delete ? ` disabled title="${escapeHtml(locks.delete)}"` : ` title="このルートを消す"`}>消す</button></span>`;
      return `<li${r.id === state.selected ? ` class="selected"` : ""}><span class="row-main"><strong>${escapeHtml(r.name)}</strong> <span class="hint">${campLineHtml(r.camps)} ・ ${escapeHtml(info)}</span></span>${buttons}</li>`;
    })
    .join("");
}

let pending: { action: "rename" | "delete"; route: Route } | null = null;

function open(opts: Options, action: "rename" | "delete", id: string) {
  const route = opts.routes().find((r) => r.id === id);
  if (!route || route.builtin) return;
  pending = { action, route };
  const locks = routeLocks(route, opts.uses().find((u) => u.route_id === id), opts.state());
  $("route-dialog-title").textContent = action === "rename" ? "このルートの名前を変えますか" : "このルートを消しますか";
  $("route-dialog-what").textContent = `${route.name}（${campLine(route.camps)}）`;
  $("route-dialog-name-field").hidden = action !== "rename";
  $<HTMLInputElement>("route-dialog-name").value = route.name;
  const withTrials = $<HTMLInputElement>("route-dialog-with-trials");
  withTrials.checked = false;
  $("route-dialog-trials-field").hidden = action !== "delete" || locks.deleteTrials === 0 || locks.delete !== null;
  $("route-dialog-trials-text").textContent = `このルートの試行 ${locks.deleteTrials} 件もすべて消します`;
  const ok = $<HTMLButtonElement>("route-dialog-ok");
  ok.className = action === "delete" ? "danger" : "primary";
  if (action === "rename") {
    $("route-dialog-note").textContent = "試行とお手本はそのままで、このルートの名前だけが変わります。";
    ok.textContent = "変える";
    ok.disabled = false;
  } else {
    $("route-dialog-note").textContent =
      locks.delete ??
      (locks.deleteTrials > 0
        ? `このルートの試行が ${locks.deleteTrials} 件あります。試行を残すときは、「これまでの試行」の「ルートを変える」で別のルートへ移してから消してください。試行ごと消すと、録画ファイルは残りますが元に戻せません。`
        : "このルートを使う試行とお手本はありません。元に戻せません。");
    ok.textContent = "消す";
    ok.disabled = locks.delete !== null || locks.deleteTrials > 0;
  }
  $<HTMLDialogElement>("route-dialog").showModal();
  // Renaming starts in the name field; deleting starts on キャンセル (DESIGN.md「ダイアログ」).
  if (action === "rename") $<HTMLInputElement>("route-dialog-name").select();
  else $<HTMLButtonElement>("route-dialog-cancel").focus();
}

async function confirm(opts: Options) {
  const dialog = $<HTMLDialogElement>("route-dialog");
  if (!pending) return dialog.close();
  const { action, route } = pending;
  const withTrials = $<HTMLInputElement>("route-dialog-with-trials").checked;
  const name = $<HTMLInputElement>("route-dialog-name").value;
  dialog.close();
  if (action === "rename") {
    await opts.call("rename_route", { routeId: route.id, name });
    return;
  }
  const done = await opts.call("delete_route", { routeId: route.id, withTrials });
  // The recording review lists trials of every route; src/review.ts reloads them.
  if (done && withTrials) window.dispatchEvent(new CustomEvent("trials-changed", { detail: { deleted: true } }));
}

/** Wires the route list's buttons to the dialog and the route form. */
export function installRouteEdit(opts: Options) {
  $("route-list").addEventListener("click", (e) => {
    const button = (e.target as HTMLElement).closest<HTMLButtonElement>("button[data-route-edit]");
    if (!button || button.disabled) return;
    const id = button.dataset.route ?? "";
    const action = button.dataset.routeEdit;
    if (action === "reorder") {
      const route = opts.routes().find((r) => r.id === id);
      if (route) opts.reorder(route);
    } else if (action === "rename" || action === "delete") {
      open(opts, action, id);
    }
  });
  $("route-dialog-with-trials").addEventListener("change", (e) => {
    $<HTMLButtonElement>("route-dialog-ok").disabled = !(e.target as HTMLInputElement).checked;
  });
  $("route-dialog-form").addEventListener("submit", (e) => {
    e.preventDefault();
    void confirm(opts);
  });
  $("route-dialog-cancel").addEventListener("click", () => $<HTMLDialogElement>("route-dialog").close());
  $("route-dialog").addEventListener("close", () => {
    pending = null;
  });
}
