import assert from "node:assert/strict";
import test from "node:test";
import { reconcileHeights, segmentHeightKey, transcriptOffsets, transcriptWindow } from "./transcriptWindow.ts";

const row = (index: number, start = index * 5, end = start + 5, text = `Segment ${index}`) => ({
  index,
  segment: { start, end, text },
});

test("measured heights are matched by stable segment key across filtering", () => {
  const rows = [row(3, 15, 20, "Three"), row(8, 40, 45, "Eight"), row(9, 45, 50, "Nine")];
  const measured = new Map([
    [segmentHeightKey(row(0).segment), 60],
    [segmentHeightKey(rows[0].segment), 240],
    [segmentHeightKey(rows[2].segment), 80],
  ]);
  assert.deepEqual(transcriptOffsets(rows, measured), [0, 240, 340, 420]);
});

test("a long transcript mounts a small window at the beginning, middle, and end", () => {
  const rows = Array.from({ length: 1200 }, (_, index) => row(index));
  const offsets = transcriptOffsets(rows, new Map());
  assert.deepEqual(transcriptWindow(offsets, -600, 400), { start: 0, end: 10 });
  assert.deepEqual(transcriptWindow(offsets, 66000, 400), { start: 655, end: 670 });
  assert.deepEqual(transcriptWindow(offsets, 130000, 400), { start: 1195, end: 1200 });
  assert.deepEqual(transcriptWindow([0], 0, 400), { start: 0, end: 0 });
});

test("reconcileHeights preserves unchanged segment heights across filter, edit, split, and merge", () => {
  const initial = [row(0, 0, 5, "Hello"), row(1, 5, 10, "World"), row(2, 10, 15, "Again")];
  const key0 = segmentHeightKey(initial[0].segment);
  const key1 = segmentHeightKey(initial[1].segment);
  const key2 = segmentHeightKey(initial[2].segment);
  const heights = new Map([[key0, 72], [key1, 88], [key2, 94]]);

  assert.equal(reconcileHeights(heights, initial, initial), heights);
  assert.equal(reconcileHeights(heights, initial, initial.map((r) => ({ ...r }))), heights);

  const edited = [initial[0], row(1, 5, 10, "Updated"), initial[2]];
  assert.deepEqual(reconcileHeights(heights, initial, edited), new Map([[key0, 72], [key2, 94]]));

  const filtered = [initial[0], initial[2]];
  assert.deepEqual(reconcileHeights(heights, initial, filtered), new Map([[key0, 72], [key2, 94]]));

  const split = [initial[0], row(1, 5, 7.5, "Wo"), row(2, 7.5, 10, "rld"), row(3, 10, 15, "Again")];
  assert.deepEqual(reconcileHeights(heights, initial, split), new Map([[key0, 72], [key2, 94]]));
});
