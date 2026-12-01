// Run with `pnpm test` (Node's test runner strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";

import { type ReferenceItem, deleteNote, referenceListHtml } from "../src/referenceedit.ts";

const a: ReferenceItem = { id: "ref-1", name: "お手本 A", champion: "Talon", kills: [79, 90.8, 156.4], video_url: "https://www.youtube.com/watch?v=x" };
const b: ReferenceItem = { id: "ref-2", name: `<b>"B"`, champion: null, kills: [], video_url: null };

test("each reference lists its facts, then 直す, then 消す on the right", () => {
  const html = referenceListHtml([a, b], "ref-1");
  assert.match(html, /<li class="selected"><span class="row-main"><strong>お手本 A<\/strong> Talon ・ 最終撃破 2:36\.4 ・ 動画あり<\/span>/);
  // The buttons are grouped, so they wrap together and stay on the right.
  assert.match(html, /<span class="row-actions"><button[^>]*>直す<\/button><button[^>]*>消す<\/button><\/span><\/li>/);
  const edit = html.indexOf(`data-reference-edit="edit" data-reference="ref-1"`);
  const del = html.indexOf(`data-reference-edit="delete" data-reference="ref-1"`);
  assert.ok(edit > 0 && del > edit);
  assert.match(html, /class="link danger" data-reference-edit="delete"/);
  // Names are escaped; a reference without facts has none.
  assert.match(html, /<li><span class="row-main"><strong>&#60;b&#62;&#34;B&#34;<\/strong> <\/span><span class="row-actions">/);
  assert.equal(referenceListHtml([], null), "");
});

test("the delete note says what goes, what stays and that it cannot be undone", () => {
  const note = deleteNote(false);
  assert.ok(note.indexOf("消え") < note.indexOf("残ります") && note.indexOf("残ります") < note.indexOf("元に戻せません"));
  assert.doesNotMatch(note, /なし/);
  assert.match(deleteNote(true), /お手本は「なし」になります/);
});
