// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import {
  type OwnMoment,
  type SplitRow,
  type TrialSummary,
  OWN_LEAD,
  breakdownLine,
  delta,
  duration,
  signed,
  ownSeek,
  routeRows,
  splitTable,
  trialSummaryLabel,
} from "../src/splits.ts";

test("before a trial starts, the rows carry the selected reference's times", () => {
  const rows = routeRows(["blue", "gromp"], { kills: [79, 90.8], fight_starts: [56, null] });
  assert.deepEqual(
    rows.map((r) => [r.camp, r.kill, r.ref_kill, r.ref_hit]),
    [
      ["blue", null, 79, 56],
      ["gromp", null, 90.8, null],
    ],
  );
  assert.ok(rows.every((r) => r.total_delta === null && r.segment_delta === null));
  // No reference: empty rows, as before.
  assert.ok(routeRows(["blue"], null).every((r) => r.ref_kill === null));
  // Where each fight start came from, as once a trial runs (印・被弾・手入力).
  const sourced = routeRows(["blue", "gromp"], { kills: [79, 90.8], fight_starts: [56, 80], fight_start_sources: ["mark", null] });
  assert.deepEqual(sourced.map((r) => r.ref_start_source), ["mark", null]);
  assert.match(splitTable(sourced, {}), /0:56\.0[^]*?<span class="source"/);
  assert.match(splitTable(rows, {}), /1:19\.0/);
});

const empty: SplitRow = {
  camp: "blue",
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
};

/** A killed camp compared against a reference with a fight start on both sides. */
const killed = (over: Partial<SplitRow> = {}): SplitRow => ({
  ...empty,
  kill: 80,
  segment: 25,
  hit: 57,
  start_source: "hit",
  travel: 2,
  fight: 23,
  ref_kill: 78,
  ref_hit: 56,
  ref_start_source: "hit",
  ref_segment: 23,
  ref_travel: 1,
  ref_fight: 22,
  segment_delta: 2,
  total_delta: 2,
  hit_delta: 1,
  travel_delta: 1,
  fight_delta: 1,
  ...over,
});

/** The body rows of a rendered table. */
const bodyRows = (html: string) => html.split("<tbody>")[1].split("<tr").slice(1);
const gapTitles = (html: string) => [...html.matchAll(/class="gap" title="([^"]*)"/g)].map((m) => m[1]);

test("deltas always carry a sign, with the minus sign U+2212 and no sign on 0.0", () => {
  assert.equal(signed(1.24), "+1.2");
  assert.equal(signed(-0.4), "−0.4");
  assert.equal(signed(-0.04), "0.0");
  assert.equal(signed(0), "0.0");
  assert.equal(delta(-2.5), `<span class="faster">−2.5</span>`);
  // Seconds in a sentence have a space before the unit (DESIGN.md「時刻と数字の書き方」).
  assert.equal(duration(0.6), "0.6 秒");
});

test("only deltas beyond the 0.5 s noise are colored", () => {
  assert.match(delta(0.5), /class="even"/);
  assert.match(delta(-0.5), /class="even"/);
  assert.match(delta(0.3), /class="even"/);
  assert.match(delta(0.6), /class="slower"/);
  assert.match(delta(-0.6), /class="faster"/);
});

test("a camp not reached yet shows no missing-data marks", () => {
  const unreached = { ...empty, camp: "gromp" as const, ref_kill: 95, ref_hit: 82, ref_segment: 17 };
  const [, row] = bodyRows(splitTable([killed(), unreached]));
  assert.deepEqual(gapTitles(row), []);
  assert.doesNotMatch(splitTable([killed(), unreached]), /データなし/);
});

test("a reference without any fight start is said once, not in every cell", () => {
  const noRef = { ref_hit: null, ref_start_source: null, ref_travel: null, ref_fight: null, hit_delta: null, travel_delta: null, fight_delta: null };
  const html = splitTable([killed(noRef), killed({ ...noRef, camp: "gromp" })]);
  assert.equal(html.match(/お手本に殴り始めがないので/g)?.length, 1);
  assert.ok(gapTitles(html).every((t) => !t.includes("お手本にこのキャンプの殴り始めがない")));
});

test("each missing value says which side lacks what", () => {
  const html = splitTable([
    killed({ leave: null, overlap: null }),
    killed({ camp: "gromp", ref_hit: null, ref_travel: null, ref_fight: null, hit_delta: null, travel_delta: null, fight_delta: null }),
    killed({ camp: "wolves", hit: null, start_source: null, travel: null, fight: null, hit_delta: null, travel_delta: null, fight_delta: null }),
  ]);
  const [first, second, third] = bodyRows(html).map(gapTitles);
  assert.ok(first.some((t) => t.includes("離脱開始の印がない。録画で D")));
  assert.ok(first.some((t) => t.includes("1 つ目のキャンプには前のキャンプがない")));
  assert.ok(second.some((t) => t.includes("お手本にこのキャンプの殴り始めがない")));
  assert.ok(second.every((t) => !t.includes("自分の殴り始めがない")));
  assert.ok(third.some((t) => t.includes("自分の殴り始めがない")));
  assert.ok(third.every((t) => !t.includes("お手本にこのキャンプの殴り始めがない")));
});

test("an unsplit worst segment points at the side that lacks the fight start", () => {
  const rows = [killed({ ref_hit: null, ref_travel: null, ref_fight: null, hit_delta: null, travel_delta: null, fight_delta: null })];
  const html = splitTable(rows, { loss: { index: 0, part: "segment", seconds: 2, segment_delta: 2 } });
  assert.match(html, /お手本の一覧の「直す」で殴り始めを入れると分けられる/);
  assert.doesNotMatch(html, /印 A を打つと分けられる/);
  const own = [killed({ hit: null, start_source: null, travel: null, fight: null, hit_delta: null, travel_delta: null, fight_delta: null })];
  const ownHtml = splitTable(own, { loss: { index: 0, part: "segment", seconds: 2, segment_delta: 2 } });
  assert.match(ownHtml, /印 A を打つと分けられる/);
  assert.doesNotMatch(ownHtml, /「直す」で殴り始めを入れると/);
});

test("the worst-segment line writes deltas without a unit and camp names next to their particles", () => {
  const rows = [killed({ overlap: 0.6, leave: 79 }), killed({ camp: "gromp", travel_delta: 1.1, fight_delta: 0.2 })];
  const html = splitTable(rows, { loss: { index: 1, part: "travel", seconds: 1.1, segment_delta: 1.3 } }).replace(/<[^>]+>/g, "");
  assert.match(html, /一番損した区間: グロンプ 移動で \+1\.1（区間 \+1\.3）/);
  assert.doesNotMatch(html, /[+−]\d+\.\d 秒/);
  // "青バフは早めに離れている", not "青バフ は".
  assert.match(html, /次: 青バフは早めに離れている（重なり 0\.6 秒）/);
});

test("the overall delta is split into travel and fight before the worst segment", () => {
  const rows = [killed({ total_delta: 1 }), killed({ camp: "gromp", total_delta: 7.1 })];
  const line = breakdownLine(rows, { total: 7.1, travel: -0.4, fight: 7.5, unsplit: 0 });
  // The heading above already shows the total, so the line only splits it.
  assert.equal(line.replace(/<[^>]+>/g, ""), "総合差の内訳: 移動 −0.4 / 戦闘 +7.5");
  const html = splitTable(rows, {
    breakdown: { total: 7.1, travel: -0.4, fight: 7.5, unsplit: 0 },
    loss: { index: 1, part: "travel", seconds: 1.1, segment_delta: 2.2 },
  });
  assert.ok(html.indexOf("総合差") < html.indexOf("一番損した区間"));
  const partial = breakdownLine(rows, { total: 7.1, travel: -0.4, fight: 6.5, unsplit: 1 });
  assert.match(partial.replace(/<[^>]+>/g, ""), /分けられない区間 \+1\.0$/);
  const midway = [killed({ total_delta: 1 }), { ...empty, camp: "gromp" as const, ref_kill: 95 }];
  assert.match(breakdownLine(midway, { total: 1, travel: 0.5, fight: 0.5, unsplit: 0 }), /^<p class="breakdown">青バフまで/);
});

test("the reference's fight start shows where it came from, and differing sources are flagged", () => {
  const html = splitTable([killed({ start_source: "hit", ref_start_source: "manual" })]);
  const [row] = bodyRows(html);
  assert.match(row, /手入力/);
  assert.match(row, /title="自分とお手本で殴り始めの由来が違う/);
  const same = bodyRows(splitTable([killed({ start_source: "mark", ref_start_source: "manual" })]))[0];
  assert.doesNotMatch(same, /由来が違う/);
});

test("own times link to the own recording only where the table is given one", () => {
  const row = killed({ leave: 78, start_source: "mark" });
  const plain = bodyRows(splitTable([row]))[0];
  assert.doesNotMatch(plain, /own-time/);
  const seen: OwnMoment[] = [];
  const html = bodyRows(
    splitTable([row, { ...empty, camp: "gromp" }], {
      ownVideo: (_r, i, moment) => {
        seen.push(moment);
        return `data-own-video="7" data-row="${i}" data-moment="${moment}"`;
      },
    }),
  );
  // Kill, fight start and leave start of the reached camp; nothing for the one not reached.
  assert.deepEqual(seen, ["kill", "start", "leave"]);
  assert.match(html[0], /class="link own-time" data-own-video="7" data-row="0" data-moment="kill" title="自分の録画を撃破の 5 秒前から見る">1:20.0</);
  assert.match(html[0], /data-moment="start" title="自分の録画を殴り始めの 1 秒前から見る">0:57.0<\/button> <span class="source"/);
  assert.match(html[0], /data-moment="leave" title="自分の録画を離脱開始の 2 秒前から見る">1:18.0</);
  assert.doesNotMatch(html[1], /own-time/);
  // The reference's times keep their own look.
  const both = bodyRows(splitTable([row], { refVideo: { offset: 100 }, ownVideo: () => "data-seek=\"1\"" }))[0];
  assert.match(both, /class="link ref-time"/);
  assert.match(both, /class="link own-time" data-seek="1"/);
});

test("a time without a video second stays plain", () => {
  const html = bodyRows(splitTable([killed()], { ownVideo: (_r, _i, m) => (m === "kill" ? null : "data-seek=\"3\"") }))[0];
  assert.doesNotMatch(html, /data-moment|own-time"[^>]*>1:20.0/);
  assert.match(html, /own-time" data-seek="3" title="自分の録画を殴り始め/);
});

test("own times seek to the review row's video second for that moment", () => {
  const row = { kill_seek: 10, fight_seek: 5, leave_seek: null };
  assert.equal(ownSeek(row, "kill"), 10);
  assert.equal(ownSeek(row, "start"), 5);
  assert.equal(ownSeek(row, "leave"), null);
  assert.deepEqual(OWN_LEAD, { kill: 5, start: 1, leave: 2 });
});

test("the review picker writes a trial with no kept kill like the trial history", () => {
  const aborted: TrialSummary = {
    id: 1,
    route_name: "赤始動 6 キャンプ（青終わり）",
    status: "aborted",
    kills: 0,
    camps: 6,
    last_kill: null,
    started_at_ms: null,
  };
  assert.equal(trialSummaryLabel(aborted), "日時不明 ・ 赤始動 6 キャンプ（青終わり） ・ 中断 ・ 0/6 ・ 最終撃破 --:--.-");
  assert.match(trialSummaryLabel({ ...aborted, kills: 2, last_kill: 85 }), / ・ 2\/6 ・ 最終撃破 1:25\.0$/);
});
