import assert from "node:assert/strict";
import test from "node:test";
import { reconcileHeights, transcriptOffsets, transcriptWindow } from "./transcriptWindow.ts";

test("measured heights are matched by original index after filtering", () => {
  const measured = new Map([[0, 60], [3, 240], [9, 80]]);
  assert.deepEqual(transcriptOffsets([{ index: 3 }, { index: 8 }, { index: 9 }], measured), [0, 240, 340, 420]);
});

test("a long transcript mounts a small window at the beginning, middle, and end", () => {
  const rows = Array.from({ length: 1200 }, (_, index) => ({ index }));
  const offsets = transcriptOffsets(rows, new Map());
  assert.deepEqual(transcriptWindow(offsets, -600, 400), { start: 0, end: 10 });
  assert.deepEqual(transcriptWindow(offsets, 66000, 400), { start: 655, end: 670 });
  assert.deepEqual(transcriptWindow(offsets, 130000, 400), { start: 1195, end: 1200 });
  assert.deepEqual(transcriptWindow([0], 0, 400), { start: 0, end: 0 });
});

test("reconcileHeights clears stale heights on structural shifts and drops edited rows", () => {
  const initial = [
    { index: 0, segment: { start: 0, end: 5, text: "Hello" } },
    { index: 1, segment: { start: 5, end: 10, text: "World" } },
  ];
  const heights = new Map([[0, 72], [1, 88]]);

  assert.equal(reconcileHeights(heights, initial, initial), heights);
  assert.equal(reconcileHeights(heights, initial, initial.map((r) => ({ ...r }))), heights);

  const edited = [initial[0], { index: 1, segment: { start: 5, end: 10, text: "Updated" } }];
  assert.deepEqual(reconcileHeights(heights, initial, edited), new Map([[0, 72]]));

  const shrunk = [initial[0]];
  assert.equal(reconcileHeights(heights, initial, shrunk).size, 0);

  const retranscribed = [
    { index: 0, segment: { start: 0, end: 4, text: "Hello" } },
    { index: 1, segment: { start: 4, end: 10, text: "World" } },
  ];
  assert.equal(reconcileHeights(heights, initial, retranscribed).size, 0);
});
