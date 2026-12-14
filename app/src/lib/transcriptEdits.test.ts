import assert from "node:assert/strict";
import test from "node:test";
import { latestTextUndo, pushTextUndo, remapTextUndo, splitOffset } from "./transcriptEdits.ts";

test("split offset counts Unicode characters and requires text on both sides", () => {
  const text = "é🦀  京都";
  assert.equal(splitOffset(text, 3), 2);
  assert.equal(splitOffset(text, 4), 3);
  assert.equal(splitOffset(text, 2), undefined);
  assert.equal(splitOffset(text, 0), undefined);
  assert.equal(splitOffset(text, text.length), undefined);
  assert.equal(splitOffset("  text", 2), undefined);
  assert.equal(splitOffset("text  ", 4), undefined);
  assert.equal(splitOffset(text, 1.5), undefined);
});

const segment = { start: 1, end: 2, speaker: "Saya", text: "Original" };

test("undo locates the latest saved edit and can restore earlier edits in order", () => {
  const first = { index: 0, before: segment, after: "First edit" };
  const second = { index: 0, before: { ...segment, text: first.after }, after: "Second edit" };
  const history = pushTextUndo(pushTextUndo([], first), second);
  assert.equal(latestTextUndo(history, [{ ...segment, text: second.after }]), 1);
  assert.equal(latestTextUndo(history.slice(0, 1), [second.before]), 0);
  assert.equal(latestTextUndo(history, [{ ...segment, start: 3, text: second.after }]), -1);
  assert.equal(latestTextUndo(history, [{ ...segment, text: second.after, failed: true }]), -1);
});

test("undo is bounded and follows surviving segments through structural edits", () => {
  const history = Array.from({ length: 50 }, (_, index) => ({ index, before: segment, after: "Edited" }))
    .reduce<ReturnType<typeof pushTextUndo>>(pushTextUndo, []);
  assert.equal(history.length, 30);
  assert.equal(history[0].index, 20);
  const edits = history.slice(0, 4).map((edit, index) => ({ ...edit, index, after: String(index) }));
  const positions = (items: typeof history) => items.map(({ index, after }) => [index, after]);
  assert.deepEqual(positions(remapTextUndo(edits, { kind: "split", index: 1 })), [[0, "0"], [3, "2"], [4, "3"]]);
  assert.deepEqual(positions(remapTextUndo(edits, { kind: "merge", index: 1 })), [[0, "0"], [2, "3"]]);
  assert.deepEqual(positions(remapTextUndo(edits, { kind: "retry", index: 1 })), [[0, "0"], [2, "2"], [3, "3"]]);
});
