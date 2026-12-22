import assert from "node:assert/strict";
import test from "node:test";
import {
  addLiveMarker, allAnnotationTimes, appendScratchpadTimestamp, clearLegacyAnnotations,
  createAnnotationStore, EMPTY_ANNOTATIONS, filterSegments, nearestSegmentIndex, pendingLegacyMarkCounts, readLegacyAnnotations,
  removeLiveMarker, setScratchpad, setSegmentBookmarkNote, setSegmentBookmarkTag, toggleActionCompleted, toggleSegmentBookmark,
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

test("reads old annotations and removes only the migrated entry", () => {
  const storage = memoryStorage();
  const empty = readLegacyAnnotations("first", storage);
  assert.deepEqual(empty, EMPTY_ANNOTATIONS);
  const first = addLiveMarker(toggleSegmentBookmark(empty, 1, 12), 8, "decision", "Lock API");
  const second = toggleActionCompleted(empty, "task");
  storage.setItem(storeKey, JSON.stringify({ first, second }));
  assert.deepEqual(readLegacyAnnotations("first", storage), first);
  assert.deepEqual(readLegacyAnnotations("second", storage), second);
  assert.deepEqual(pendingLegacyMarkCounts(storage), { first: 2, second: 0 });
  clearLegacyAnnotations("first", storage);
  assert.deepEqual(readLegacyAnnotations("first", storage), empty);
  assert.deepEqual(readLegacyAnnotations("second", storage), second);
  clearLegacyAnnotations("second", storage);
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
  assert.deepEqual(readLegacyAnnotations("demo", storage), { ...EMPTY_ANNOTATIONS, bookmarks: [bookmark], liveMarkers: [marker], completedActions: ["task"] });
  assert.deepEqual(readLegacyAnnotations("partial", storage), { ...EMPTY_ANNOTATIONS, liveMarkers: [marker] });
  storage.setItem(storeKey, '{"demo":');
  assert.deepEqual(readLegacyAnnotations("demo", storage), EMPTY_ANNOTATIONS);
});

test("supports reserved meeting IDs and storage that denies reads or writes", () => {
  const storage = memoryStorage();
  const empty = readLegacyAnnotations("missing", storage);
  assert.deepEqual(readLegacyAnnotations("constructor", storage), empty);
  const marked = toggleSegmentBookmark(empty, 0, 0);
  storage.setItem(storeKey, JSON.stringify({ ["__proto__"]: marked }));
  assert.deepEqual(readLegacyAnnotations("__proto__", storage), marked);
  clearLegacyAnnotations("__proto__", storage);
  assert.deepEqual(readLegacyAnnotations("__proto__", storage), empty);
  const blocked = () => { throw new Error("storage denied"); };
  const denied = { getItem: blocked, setItem: blocked, removeItem: blocked };
  assert.deepEqual(readLegacyAnnotations("demo", denied), empty);
  assert.doesNotThrow(() => clearLegacyAnnotations("demo", denied));
});

test("toggles bookmarks and edits only the matching segment tag and note", () => {
  const empty = EMPTY_ANNOTATIONS;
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
  const empty = EMPTY_ANNOTATIONS;
  const data = addLiveMarker(addLiveMarker(toggleSegmentBookmark(empty, 2, 44), 24, "question", "Review "), 76, "action", "");
  assert.notEqual(data.liveMarkers[0].id, data.liveMarkers[1].id);
  assert.equal(data.liveMarkers[0].label, "Review");
  assert.deepEqual(allAnnotationTimes(data).map(({ kind, time }) => [kind, time]), [["live", 24], ["bookmark", 44], ["live", 76]]);
  assert.deepEqual(removeLiveMarker(data, data.liveMarkers[0].id).liveMarkers, [data.liveMarkers[1]]);
  assert.deepEqual(removeLiveMarker(data, "missing"), data);
});

test("toggles completed actions independently", () => {
  const empty = EMPTY_ANNOTATIONS;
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
  const data = toggleSegmentBookmark(toggleSegmentBookmark(EMPTY_ANNOTATIONS, 1, 2), 2, 3);
  const options = { speaker: null, onlyBookmarked: false, bookmarks: data.bookmarks };
  assert.deepEqual(filterSegments(segments, options).map(({ index }) => index), [0, 1, 2, 3]);
  assert.deepEqual(filterSegments(segments, { ...options, speaker: "A" }).map(({ index }) => index), [0, 2]);
  assert.deepEqual(filterSegments(segments, { ...options, onlyBookmarked: true }).map(({ index }) => index), [1, 2]);
  assert.deepEqual(filterSegments(segments, { ...options, speaker: "A", onlyBookmarked: true }), [{ index: 2, segment: segments[2] }]);
});

test("appends a timestamp without an extra newline or changes to the existing notes", () => {
  assert.equal(appendScratchpadTimestamp(EMPTY_ANNOTATIONS, 3.9).scratchpad, "[00:03] ");
  for (const text of ["Check API", "Check API\n"]) {
    const data = setScratchpad(EMPTY_ANNOTATIONS, text);
    assert.equal(appendScratchpadTimestamp(data, 78).scratchpad, "Check API\n[01:18] ");
    assert.equal(data.scratchpad, text);
  }
});

test("legacy annotations survive a failed migration and clear after the next successful save", async () => {
  const storage = memoryStorage();
  const marked = toggleSegmentBookmark(EMPTY_ANNOTATIONS, 1, 20);
  storage.setItem(storeKey, JSON.stringify({ old: { bookmarks: marked.bookmarks } }));
  let available = false;
  const store = createAnnotationStore(async () => {
    if (!available) throw new Error("disk full");
  }, storage);

  const migration = store.open("old", EMPTY_ANNOTATIONS);
  assert.ok(migration);
  await assert.rejects(migration, /disk full/);
  assert.deepEqual(readLegacyAnnotations("old", storage), marked);
  assert.deepEqual(store.get("old"), marked);
  available = true;
  await store.flush("old");
  assert.equal(storage.getItem(storeKey), null);
});

test("persisted annotations take precedence over legacy storage", () => {
  const storage = memoryStorage();
  storage.setItem(storeKey, JSON.stringify({ old: { completedActions: ["legacy"] } }));
  const store = createAnnotationStore(async () => assert.fail("unexpected migration"), storage);
  const disk = setScratchpad(EMPTY_ANNOTATIONS, "Current disk text");
  assert.equal(store.open("old", disk), undefined);
  assert.deepEqual(store.get("old"), disk);
});

test("rapid edits serialize and flush the latest snapshot without replacing it on reopen", async () => {
  const started = Promise.withResolvers<void>();
  const release = Promise.withResolvers<void>();
  const written: string[] = [];
  const store = createAnnotationStore(async (_id, data) => {
    if (written.length === 0) {
      started.resolve();
      await release.promise;
    }
    written.push(data.scratchpad);
  }, memoryStorage());
  store.open("A", EMPTY_ANNOTATIONS);
  const first = store.edit("A", (data) => setScratchpad(data, "first"));
  await started.promise;
  const second = store.edit("A", (data) => setScratchpad(data, "second"));
  const latest = store.edit("A", (data) => appendScratchpadTimestamp(setScratchpad(data, "latest"), 9));
  store.open("A", EMPTY_ANNOTATIONS);
  const flushed = store.flush("A");
  assert.equal(store.get("A")?.scratchpad, "latest\n[00:09] ");
  assert.deepEqual(written, []);
  release.resolve();
  await Promise.all([first, second, latest, flushed]);
  assert.deepEqual(written, ["first", "latest\n[00:09] "]);
});

test("an optimistic action toggle stays in a scratchpad edit queued while it saves", async () => {
  const started = Promise.withResolvers<void>();
  const release = Promise.withResolvers<void>();
  let disk = EMPTY_ANNOTATIONS;
  const store = createAnnotationStore(async (_id, data) => { disk = data; }, memoryStorage());
  const key = '["Send report",0]';
  store.open("pilot", disk);
  const action = store.toggleAction({
    id: "pilot", key, load: async () => disk,
    toggle: async () => {
      started.resolve();
      await release.promise;
      disk = toggleActionCompleted(disk, key);
      return disk;
    },
  });
  assert.ok(action);
  await started.promise;
  const edit = store.edit("pilot", (data) => setScratchpad(data, "Follow up"));
  assert.equal(store.isActionPending("pilot", key), true);
  assert.equal(store.isActionCompleted("pilot", key, false), true);
  assert.deepEqual(store.get("pilot"), { ...EMPTY_ANNOTATIONS, completedActions: [key], scratchpad: "Follow up" });
  assert.deepEqual(disk, EMPTY_ANNOTATIONS);
  release.resolve();
  await Promise.all([action, edit]);
  assert.equal(store.isActionPending("pilot", key), false);
  assert.deepEqual(disk, { ...EMPTY_ANNOTATIONS, completedActions: [key], scratchpad: "Follow up" });
  assert.deepEqual(store.get("pilot"), disk);
});

test("a failed inbox toggle rolls back and a successful one seeds the unopened meeting cache", async () => {
  const disk = setScratchpad(EMPTY_ANNOTATIONS, "Existing notes");
  const store = createAnnotationStore(async () => assert.fail("unexpected snapshot save"), memoryStorage());
  const key = '["Send report",0]';
  const toggle = (persist: () => Promise<typeof disk>) =>
    store.toggleAction({ id: "pilot", key, load: async () => disk, toggle: persist });
  const failed = toggle(async () => { throw new Error("disk full"); });
  assert.ok(failed);
  assert.equal(store.isActionCompleted("pilot", key, false), true);
  await assert.rejects(failed, /disk full/);
  assert.equal(store.isActionCompleted("pilot", key, false), false);
  await toggle(async () => toggleActionCompleted(disk, key));
  assert.deepEqual(store.get("pilot"), { ...disk, completedActions: [key] });
});

test("scratchpad and margin-note edits share a trailing save", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const written: string[][] = [];
  const store = createAnnotationStore(async (_id, data) => {
    written.push([data.scratchpad, data.bookmarks[0].note]);
  }, memoryStorage());
  store.open("meeting", toggleSegmentBookmark(EMPTY_ANNOTATIONS, 0, 0));

  const first = store.edit("meeting", (data) => setScratchpad(data, "Draft"));
  t.mock.timers.tick(250);
  const second = store.edit("meeting", (data) => setSegmentBookmarkNote(data, 0, "Remember this"));
  t.mock.timers.tick(299);
  await Promise.resolve();
  assert.deepEqual(written, []);
  assert.equal(store.get("meeting")?.bookmarks[0].note, "Remember this");

  t.mock.timers.tick(1);
  await Promise.all([first, second]);
  assert.deepEqual(written, [["Draft", "Remember this"]]);
});

test("flush writes a pending draft immediately and reports a disk failure", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const written: string[] = [];
  let available = false;
  const store = createAnnotationStore(async (_id, data) => {
    if (!available) throw new Error("disk full");
    written.push(data.scratchpad);
  }, memoryStorage());
  store.open("meeting", EMPTY_ANNOTATIONS);
  const pending = store.edit("meeting", (data) => setScratchpad(data, "Carry forward"));
  assert.ok(pending);
  await Promise.all([assert.rejects(pending, /disk full/), assert.rejects(store.flush("meeting"), /disk full/)]);
  assert.deepEqual(written, []);
  assert.equal(store.get("meeting")?.scratchpad, "Carry forward");

  available = true;
  await store.flush("meeting");
  t.mock.timers.tick(300);
  assert.deepEqual(written, ["Carry forward"]);
});

test("live marker label edits debounce while marker tag changes save immediately", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const written: { tag: string; label: string }[] = [];
  const store = createAnnotationStore(async (_id, data) => {
    const marker = data.liveMarkers[0];
    written.push({ tag: marker.tag, label: marker.label });
  }, memoryStorage());
  const seeded = addLiveMarker(EMPTY_ANNOTATIONS, 42, "key", "");
  const markerId = seeded.liveMarkers[0].id;
  store.open("meeting", seeded);

  const edit1 = store.edit("meeting", (data) => ({
    ...data,
    liveMarkers: data.liveMarkers.map((m) => m.id === markerId ? { ...m, label: "L" } : m),
  }));
  t.mock.timers.tick(200);
  const edit2 = store.edit("meeting", (data) => ({
    ...data,
    liveMarkers: data.liveMarkers.map((m) => m.id === markerId ? { ...m, label: "Lock API" } : m),
  }));
  t.mock.timers.tick(299);
  await Promise.resolve();
  assert.deepEqual(written, []);

  t.mock.timers.tick(1);
  await Promise.all([edit1, edit2]);
  assert.deepEqual(written, [{ tag: "key", label: "Lock API" }]);

  await store.edit("meeting", (data) => ({
    ...data,
    liveMarkers: data.liveMarkers.map((m) => m.id === markerId ? { ...m, tag: "decision" } : m),
  }));
  assert.deepEqual(written, [
    { tag: "key", label: "Lock API" },
    { tag: "decision", label: "Lock API" },
  ]);
});

test("flushAll persists pending debounced edits across all meetings immediately", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const written: [string, string][] = [];
  const store = createAnnotationStore(async (id, data) => {
    written.push([id, data.scratchpad]);
  }, memoryStorage());
  store.open("first", EMPTY_ANNOTATIONS);
  store.open("second", EMPTY_ANNOTATIONS);

  const p1 = store.edit("first", (data) => setScratchpad(data, "Alpha"));
  const p2 = store.edit("second", (data) => setScratchpad(data, "Beta"));
  assert.deepEqual(written, []);

  await store.flushAll();
  await Promise.all([p1, p2]);
  assert.deepEqual(written, [["first", "Alpha"], ["second", "Beta"]]);
});

test("subscribe notifies only the edited meeting and keeps snapshots referentially stable", async () => {
  const store = createAnnotationStore(async () => {}, memoryStorage());
  store.open("a", EMPTY_ANNOTATIONS);
  store.open("b", EMPTY_ANNOTATIONS);
  let callsA = 0;
  let callsB = 0;
  const unsubA = store.subscribe("a", () => { callsA += 1; });
  const unsubB = store.subscribe("b", () => { callsB += 1; });

  const initialA = store.get("a");
  assert.equal(store.get("a"), initialA);
  const save = store.edit("a", (data) => setScratchpad(data, "hello"));
  assert.equal(callsA, 1);
  assert.equal(callsB, 0);
  const updatedA = store.get("a");
  assert.equal(updatedA?.scratchpad, "hello");
  assert.equal(updatedA?.bookmarks, initialA?.bookmarks);
  assert.equal(store.get("a"), updatedA);

  store.edit("a", (data) => data);
  assert.equal(callsA, 1);

  unsubA();
  unsubB();
  const save2 = store.edit("a", (data) => setScratchpad(data, "world"));
  assert.equal(callsA, 1);
  await store.flushAll();
  await Promise.all([save, save2]);
});
