// The page's error band (DESIGN.md「エラー」): what was being done, why it
// failed and what to do, said to the user in the polite form.

/** What each command was trying to do, for the band's first words. */
const ACTIONS: Record<string, string> = {
  save_reference: "お手本を保存できませんでした",
  update_reference: "お手本を直せませんでした",
  reference_from_trial: "試行からお手本を作れませんでした",
  delete_reference: "お手本を消せませんでした",
  save_route: "ルートを保存できませんでした",
  rename_route: "ルートの名前を変えられませんでした",
  reorder_route: "ルートの順番を直せませんでした",
  delete_route: "ルートを消せませんでした",
  delete_trial: "試行を消せませんでした",
  reroute_trial: "試行のルートを付け替えられませんでした",
  set_trial_excluded: "集計に入れるかを切り替えられませんでした",
  manual_split: "手動で区切れませんでした",
  undo_split: "区切りを取り消せませんでした",
  set_trend_filter: "推移の絞り込みを変えられませんでした",
  set_stats_filter: "集計の絞り込みを変えられませんでした",
  select_route: "ルートを選べませんでした",
  select_reference: "お手本を選べませんでした",
  set_record_trials: "記録を切り替えられませんでした",
  set_recording: "録画を切り替えられませんでした",
};

/**
 * "お手本を保存できませんでした。時刻として読めません: …（例: 1:42.3）". The
 * reason from the backend already says what to do; a reason without its own
 * full stop gets one.
 */
export function errorMessage(command: string, error: unknown): string {
  const action = ACTIONS[command] ?? "操作できませんでした";
  const reason = String(error).replace(/^Error:\s*/, "").trim();
  if (!reason) return `${action}。もう一度試してください。`;
  return `${action}。${reason}${/[。）)]$/.test(reason) ? "" : "。"}`;
}
