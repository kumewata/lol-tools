// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import { type Route, describeUse, routeLocks } from "../src/routeedit.ts";

const mine: Route = { id: "mine", name: "青 3", camps: ["blue", "gromp", "wolves"], builtin: false };
const preset: Route = { id: "red-6", name: "赤始動", camps: ["red"], builtin: true };
const idle = { selected: "red-6", running: null };
const unused = { route_id: "mine", trials: 0, references: [] };

test("the use names trial counts and references", () => {
  assert.equal(describeUse(unused), "");
  assert.equal(describeUse({ route_id: "mine", trials: 3, references: ["A", "B"] }), "試行 3 件、お手本「A」「B」");
});

test("an unused route that is not selected can be reordered and deleted", () => {
  assert.deepEqual(routeLocks(mine, unused, idle), { reorder: null, delete: null, deleteTrials: 0 });
});

test("a route with trials keeps its camps but can go with its trials", () => {
  const locks = routeLocks(mine, { ...unused, trials: 2 }, idle);
  assert.match(locks.reorder!, /試行 2 件が使っている/);
  assert.equal(locks.delete, null);
  assert.equal(locks.deleteTrials, 2);
});

test("a reference stops both, and so does selecting or running the route", () => {
  const ref = routeLocks(mine, { ...unused, references: ["プロ"] }, idle);
  assert.match(ref.reorder!, /お手本「プロ」/);
  assert.match(ref.delete!, /お手本を先に消す/);
  const selected = routeLocks(mine, unused, { selected: "mine", running: null });
  assert.equal(selected.reorder, null);
  assert.match(selected.delete!, /いま選んでいる/);
  const running = routeLocks(mine, unused, { selected: "mine", running: "mine" });
  assert.match(running.reorder!, /走っている/);
  assert.ok(running.delete);
});

test("presets can be neither reordered nor deleted", () => {
  const locks = routeLocks(preset, undefined, idle);
  assert.ok(locks.reorder);
  assert.ok(locks.delete);
});
