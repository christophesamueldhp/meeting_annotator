import assert from "node:assert/strict";
import test from "node:test";
import {
  addLiveMarker, allAnnotationTimes, clearAnnotations, filterSegments, loadAnnotations, nearestSegmentIndex,
  removeLiveMarker, saveAnnotations, setSegmentBookmarkNote, setSegmentBookmarkTag, toggleActionCompleted,
  toggleSegmentBookmark,
} from "./annotations.ts";

const storeKey = "meeting-annotator:annotations:v1";

function memoryStorage() {
  const map = new Map<string, string>();
  return {
    getItem: (key: string) => map.get(key) ?? null,
    setItem: (key: string, value: string) => { map.set(key, value); },
    removeItem: (key: string) => { map.delete(key); },
  };
}

test("stores each meeting independently and removes only the requested entry", () => {
  const storage = memoryStorage();
  const empty = loadAnnotations("first", storage);
  assert.deepEqual(empty, { bookmarks: [], liveMarkers: [], completedActions: [] });
  const first = addLiveMarker(toggleSegmentBookmark(empty, 1, 12), 8, "decision", "Lock API");
  const second = toggleActionCompleted(empty, "task");
  saveAnnotations("first", first, storage);
  saveAnnotations("second", second, storage);
  assert.deepEqual(loadAnnotations("first", storage), first);
  assert.deepEqual(loadAnnotations("second", storage), second);
  clearAnnotations("first", storage);
  assert.deepEqual(loadAnnotations("first", storage), empty);
  assert.deepEqual(loadAnnotations("second", storage), second);
  clearAnnotations("second", storage);
  assert.equal(storage.getItem(storeKey), null);
});

test("validates records and salvages valid items from older or damaged entries", () => {
  const storage = memoryStorage();
  const bookmark = { segmentIndex: 3, start: 25, tag: "question", note: "Clarify first", createdAt: 300 };
  const marker = { id: "marker", time: 180, tag: "action", label: "Assign review", createdAt: 200 };
  storage.setItem(storeKey, JSON.stringify({
    demo: {
      bookmarks: [bookmark, { ...bookmark, start: -1 }, { ...bookmark, segmentIndex: 1.5 }, { ...bookmark, tag: "unknown" }, null],
      liveMarkers: [marker, { ...marker, time: "180" }, { ...marker, id: "" }, { ...marker, label: null }],
      completedActions: ["task", 16, { task: "other" }],
    },
    partial: { liveMarkers: [marker] },
  }));
  assert.deepEqual(loadAnnotations("demo", storage), { bookmarks: [bookmark], liveMarkers: [marker], completedActions: ["task"] });
  assert.deepEqual(loadAnnotations("partial", storage), { bookmarks: [], liveMarkers: [marker], completedActions: [] });
  storage.setItem(storeKey, '{"demo":');
  assert.deepEqual(loadAnnotations("demo", storage), { bookmarks: [], liveMarkers: [], completedActions: [] });
  saveAnnotations("demo", { bookmarks: [bookmark], liveMarkers: [marker], completedActions: [] }, storage);
  assert.equal(loadAnnotations("demo", storage).bookmarks.length, 1);
});

test("supports reserved meeting IDs and storage that denies reads or writes", () => {
  const storage = memoryStorage();
  const empty = loadAnnotations("missing", storage);
  assert.deepEqual(loadAnnotations("constructor", storage), empty);
  const marked = toggleSegmentBookmark(empty, 0, 0);
  saveAnnotations("__proto__", marked, storage);
  assert.deepEqual(loadAnnotations("__proto__", storage), marked);
  clearAnnotations("__proto__", storage);
  assert.deepEqual(loadAnnotations("__proto__", storage), empty);
  const blocked = () => { throw new Error("storage denied"); };
  const denied = { getItem: blocked, setItem: blocked, removeItem: blocked };
  assert.deepEqual(loadAnnotations("demo", denied), empty);
  assert.doesNotThrow(() => saveAnnotations("demo", marked, denied));
  assert.doesNotThrow(() => clearAnnotations("demo", denied));
});

test("toggles bookmarks and edits only the matching segment tag and note", () => {
  const empty = loadAnnotations("demo", memoryStorage());
  const key = toggleSegmentBookmark(empty, 0, 0);
  const marked = toggleSegmentBookmark(key, 2, 80, "action");
  const tagged = setSegmentBookmarkTag(marked, 2, "decision");
  const noted = setSegmentBookmarkNote(tagged, 2, "Check the contract");
  assert.equal(empty.bookmarks.length, 0);
  assert.equal(noted.bookmarks[0].tag, "key");
  assert.deepEqual(noted.bookmarks[1], { ...marked.bookmarks[1], tag: "decision", note: "Check the contract" });
  assert.deepEqual(setSegmentBookmarkNote(noted, 99, "ignored"), noted);
  assert.deepEqual(toggleSegmentBookmark(noted, 2, 80), key);
});

test("assigns unique live marker IDs and merges marks in chronological order", () => {
  const empty = loadAnnotations("demo", memoryStorage());
  const data = addLiveMarker(addLiveMarker(toggleSegmentBookmark(empty, 2, 44), 24, "question", "Review "), 76, "action", "");
  assert.notEqual(data.liveMarkers[0].id, data.liveMarkers[1].id);
  assert.equal(data.liveMarkers[0].label, "Review");
  assert.deepEqual(allAnnotationTimes(data).map(({ kind, time }) => [kind, time]), [["live", 24], ["bookmark", 44], ["live", 76]]);
  assert.deepEqual(removeLiveMarker(data, data.liveMarkers[0].id).liveMarkers, [data.liveMarkers[1]]);
  assert.deepEqual(removeLiveMarker(data, "missing"), data);
});

test("toggles completed actions independently", () => {
  const empty = loadAnnotations("demo", memoryStorage());
  const first = toggleActionCompleted(empty, "write");
  const both = toggleActionCompleted(first, "review");
  assert.deepEqual(both.completedActions, ["write", "review"]);
  assert.deepEqual(toggleActionCompleted(both, "write").completedActions, ["review"]);
  assert.deepEqual(first.completedActions, ["write"]);
});

test("chooses a containing segment or the closest segment through a gap", () => {
  const segments = [{ start: 4, end: 10 }, { start: 20, end: 27 }, { start: 30, end: 40 }];
  assert.equal(nearestSegmentIndex([], 15), -1);
  assert.equal(nearestSegmentIndex(segments, 0), 0);
  assert.equal(nearestSegmentIndex(segments, 8), 0);
  assert.equal(nearestSegmentIndex(segments, 14), 0);
  assert.equal(nearestSegmentIndex(segments, 18), 1);
  assert.equal(nearestSegmentIndex(segments, 200), 2);
});

test("combines filters without renumbering segment indices", () => {
  const segments = [{ speaker: "A" }, { speaker: "B" }, { speaker: "A" }, { speaker: "B" }];
  const data = toggleSegmentBookmark(toggleSegmentBookmark(loadAnnotations("demo", memoryStorage()), 1, 2), 2, 3);
  const options = { speaker: null, onlyBookmarked: false, bookmarks: data.bookmarks };
  assert.deepEqual(filterSegments(segments, options).map(({ index }) => index), [0, 1, 2, 3]);
  assert.deepEqual(filterSegments(segments, { ...options, speaker: "A" }).map(({ index }) => index), [0, 2]);
  assert.deepEqual(filterSegments(segments, { ...options, onlyBookmarked: true }).map(({ index }) => index), [1, 2]);
  assert.deepEqual(filterSegments(segments, { ...options, speaker: "A", onlyBookmarked: true }), [{ index: 2, segment: segments[2] }]);
});
