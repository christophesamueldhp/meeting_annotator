import { test } from "node:test";
import assert from "node:assert/strict";
import { currentIndex, lanes, markerRows, meetingLength, assigneeIndex, segmentAtTime, speakerColor, speakerInk, stripRuns, ticks } from "./timeline.ts";

const segs = [
  { speaker: "a", start: 0, end: 10 },
  { speaker: "b", start: 10, end: 40 },
  { speaker: "a", start: 50, end: 60 },
];

test("lanes give each speaker its share of speech and its spans in percent", () => {
  assert.deepEqual(lanes(segs, ["a", "b"], 100), [
    { label: "a", index: 0, share: 40, spans: [{ left: 0, width: 10 }, { left: 50, width: 10 }] },
    { label: "b", index: 1, share: 60, spans: [{ left: 10, width: 30 }] },
  ]);
});

test("lanes are empty for an empty meeting", () => {
  assert.deepEqual(lanes([], ["a"], 0), [{ label: "a", index: 0, share: 0, spans: [] }]);
});

test("meeting length falls back to the last segment end", () => {
  assert.equal(meetingLength(segs, 0), 60);
  assert.equal(meetingLength(segs, 75), 75);
});

test("ticks use the smallest step that gives at most six", () => {
  assert.deepEqual(ticks(2530), [0, 600, 1200, 1800, 2400]);
  assert.deepEqual(ticks(240), [0, 60, 120, 180, 240]);
  assert.deepEqual(ticks(4 * 3600), [0, 3600, 7200, 10800, 14400]);
  assert.deepEqual(ticks(0), []);
});

test("the current segment is the last one that started", () => {
  const starts = [{ start: 2 }, { start: 5 }, { start: 9 }];
  assert.equal(currentIndex(starts, 6), 1);
  assert.equal(currentIndex(starts, 9), 2);
  assert.equal(currentIndex(starts, 1), -1);
});

test("nearby and identical marker centers each get a free row", () => {
  assert.deepEqual(markerRows([43, 46, 46, 67, 91]), { rows: [0, 1, 2, 0, 0], count: 3 });
  assert.deepEqual(markerRows([0, 24, 48]), { rows: [0, 0, 0], count: 1 });
  assert.deepEqual(markerRows([]), { rows: [], count: 0 });
});

test("strip runs merge equal neighbours", () => {
  assert.deepEqual(stripRuns([0, 0, null, 1]), [
    { index: 0, width: 50 },
    { index: null, width: 25 },
    { index: 1, width: 25 },
  ]);
  assert.deepEqual(stripRuns([]), []);
});

test("assignees match speaker names without case or spaces", () => {
  assert.equal(assigneeIndex("  rina ", ["Saya", "Rina"]), 1);
  assert.equal(assigneeIndex("Tono", ["Saya", "Rina"]), null);
  assert.equal(assigneeIndex(null, ["Saya"]), null);
});

test("speaker colours cycle through eight", () => {
  assert.equal(speakerColor(1), "var(--spk-1)");
  assert.equal(speakerColor(9), "var(--spk-1)");
});

test("spans stay inside the track", () => {
  const odd = [
    { speaker: "a", start: 90, end: 120 },
    { speaker: "a", start: 50, end: 40 },
  ];
  assert.deepEqual(lanes(odd, ["a"], 100)[0].spans, [{ left: 90, width: 10 }]);
});

test("strip run widths come from whole bucket counts", () => {
  assert.deepEqual(stripRuns([0, 0, 0, 1, 1, 1]), [
    { index: 0, width: 50 },
    { index: 1, width: 50 },
  ]);
});

test("each speaker colour has its own text colour", () => {
  assert.equal(speakerInk(1), "var(--on-spk-1)");
  assert.equal(speakerInk(9), "var(--on-spk-1)");
});

test("playback lookup matches the last start across equal starts, gaps, and bounds", () => {
  const segments = [{ start: 2 }, { start: 2 }, { start: 7 }, { start: 12 }];
  for (const time of [-Infinity, 0, 2, 5, 7, 12, Infinity, NaN]) {
    assert.equal(currentIndex(segments, time), segments.findLastIndex(({ start }) => start <= time));
  }
  assert.equal(currentIndex([], 10), -1);
});

test("the scrub preview picks the first containing segment including overlaps and shared boundaries", () => {
  const segments = [
    { start: 2, end: 9 },
    { start: 3, end: 4 },
    { start: 9, end: 13 },
    { start: 15, end: 18 },
  ];
  const lookup = segmentAtTime(segments);
  for (let time = 0; time <= 20; time += 0.5) {
    assert.equal(lookup(time), segments.find(({ start, end }) => start <= time && end >= time));
  }
});
