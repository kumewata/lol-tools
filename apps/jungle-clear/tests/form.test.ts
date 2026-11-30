// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import { saveThenReset } from "../src/form.ts";

test("a saved form is emptied", async () => {
  const form = { name: "青始動 クルーグ抜き", draft: ["blue", "gromp"] };
  const done = await saveThenReset(
    async () => true,
    () => {
      form.name = "";
      form.draft = [];
    },
  );
  assert.equal(done, true);
  assert.deepEqual(form, { name: "", draft: [] });
});

test("a refused save keeps what was typed", async () => {
  let resets = 0;
  const done = await saveThenReset(
    async () => false,
    () => resets++,
  );
  assert.equal(done, false);
  assert.equal(resets, 0);
});

test("the form is emptied only after the save has finished", async () => {
  const order: string[] = [];
  await saveThenReset(
    async () => {
      await Promise.resolve();
      order.push("saved");
      return true;
    },
    () => order.push("reset"),
  );
  assert.deepEqual(order, ["saved", "reset"]);
});
