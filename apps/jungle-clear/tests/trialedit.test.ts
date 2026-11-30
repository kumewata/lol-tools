// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import { campRenames } from "../src/trialedit.ts";

test("a move keeps the kill order and takes the new route's camps", () => {
  assert.deepEqual(
    campRenames(3, ["red", "krugs", "raptors", "wolves", "blue", "gromp"], ["blue", "gromp", "wolves", "raptors", "red", "krugs"]),
    [
      { from: "red", to: "blue" },
      { from: "krugs", to: "gromp" },
      { from: "raptors", to: "wolves" },
    ],
  );
});

test("an unknown old route shows no old camp", () => {
  assert.deepEqual(campRenames(2, [], ["blue", "gromp", "wolves"]), [
    { from: null, to: "blue" },
    { from: null, to: "gromp" },
  ]);
});
