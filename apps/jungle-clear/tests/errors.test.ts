// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import { errorMessage } from "../src/errors.ts";

test("the error band says what was being done, then the backend's reason", () => {
  assert.equal(
    errorMessage("save_reference", "3 つ目のキャンプの撃破: 「1:6x.2」は時刻として読めません（例: 1:42.3）"),
    "お手本を保存できませんでした。3 つ目のキャンプの撃破: 「1:6x.2」は時刻として読めません（例: 1:42.3）",
  );
  assert.equal(errorMessage("save_route", "ルート名とキャンプを 1 つ以上入れてください"), "ルートを保存できませんでした。ルート名とキャンプを 1 つ以上入れてください。");
  assert.equal(errorMessage("unknown_command", new Error("x")), "操作できませんでした。x。");
  assert.equal(errorMessage("delete_trial", ""), "試行を消せませんでした。もう一度試してください。");
});
