import type { AnnotationTag, LiveMarker, MeetingAnnotations, SegmentBookmark } from "../api.ts";
import { formatTimestamp } from "../format.ts";
import { createSaveQueue } from "./saveQueue.ts";

export const ANNOTATION_TAGS: readonly AnnotationTag[] = ["key", "decision", "action", "question"];
export const EMPTY_ANNOTATIONS: MeetingAnnotations = {
  bookmarks: [], liveMarkers: [], completedActions: [], scratchpad: "",
};

export type AnnotationTime =
  | ({ kind: "bookmark"; time: number } & SegmentBookmark)
  | ({ kind: "live" } & LiveMarker);

type AnnotationStorage = Pick<Storage, "getItem" | "setItem" | "removeItem">;
const STORAGE_KEY = "meeting-annotator:annotations:v1";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isTag(value: unknown): value is AnnotationTag {
  return ANNOTATION_TAGS.some((tag) => tag === value);
}

function isTime(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function isBookmark(value: unknown): value is SegmentBookmark {
  return isRecord(value) && isTime(value.segmentIndex) && Number.isSafeInteger(value.segmentIndex) &&
    isTime(value.start) && isTag(value.tag) && typeof value.note === "string" &&
    isTime(value.createdAt) && Number.isSafeInteger(value.createdAt);
}

function isMarker(value: unknown): value is LiveMarker {
  return isRecord(value) && typeof value.id === "string" && value.id.length > 0 &&
    isTime(value.time) && isTag(value.tag) && typeof value.label === "string" &&
    isTime(value.createdAt) && Number.isSafeInteger(value.createdAt);
}

function entries(storage: AnnotationStorage): Record<string, unknown> {
  try {
    const raw: unknown = JSON.parse(storage.getItem(STORAGE_KEY) ?? "null");
    return isRecord(raw) ? raw : {};
  } catch {
    return {};
  }
}

function parseLegacyAnnotations(meeting: unknown): MeetingAnnotations {
  if (!isRecord(meeting)) return EMPTY_ANNOTATIONS;
  return {
    bookmarks: Array.isArray(meeting.bookmarks) ? meeting.bookmarks.filter(isBookmark) : [],
    liveMarkers: Array.isArray(meeting.liveMarkers) ? meeting.liveMarkers.filter(isMarker) : [],
    completedActions: Array.isArray(meeting.completedActions)
      ? meeting.completedActions.filter((key: unknown): key is string => typeof key === "string")
      : [],
    scratchpad: typeof meeting.scratchpad === "string" ? meeting.scratchpad : "",
  };
}

export function readLegacyAnnotations(meetingId: string, storage?: AnnotationStorage): MeetingAnnotations {
  try {
    const data = entries(storage ?? localStorage);
    return Object.hasOwn(data, meetingId) ? parseLegacyAnnotations(data[meetingId]) : EMPTY_ANNOTATIONS;
  } catch {
    return EMPTY_ANNOTATIONS;
  }
}

export function clearLegacyAnnotations(meetingId: string, storage?: AnnotationStorage): void {
  try {
    const target = storage ?? localStorage;
    const all = entries(target);
    delete all[meetingId];
    if (Object.keys(all).length) target.setItem(STORAGE_KEY, JSON.stringify(all));
    else target.removeItem(STORAGE_KEY);
  } catch {
  }
}

export function annotationCount(data: MeetingAnnotations): number {
  return data.bookmarks.length + data.liveMarkers.length;
}

export function pendingLegacyMarkCounts(storage?: AnnotationStorage): Record<string, number> {
  try {
    return Object.fromEntries(Object.entries(entries(storage ?? localStorage)).map(([id, entry]) =>
      [id, annotationCount(parseLegacyAnnotations(entry))]));
  } catch {
    return {};
  }
}

export function hasAnnotations(data: MeetingAnnotations): boolean {
  return annotationCount(data) > 0 || data.completedActions.length > 0 || data.scratchpad.length > 0;
}

interface AnnotationDraft {
  data: MeetingAnnotations;
  saved: MeetingAnnotations;
  snapshot: MeetingAnnotations;
  migrateLegacy: boolean;
}

const TEXT_SAVE_DELAY_MS = 300;

interface DelayedSave {
  timer: ReturnType<typeof setTimeout>;
  promise: Promise<void>;
  finish: (write: boolean) => void;
}

export type AnnotationStore = ReturnType<typeof createAnnotationStore>;

export function createAnnotationStore(
  save: (id: string, data: MeetingAnnotations) => Promise<void>,
  storage?: AnnotationStorage,
) {
  const drafts = new Map<string, AnnotationDraft>();
  const saves = createSaveQueue();
  const pendingActions = new Map<string, Set<string>>();
  const delayed = new Map<string, DelayedSave>();
  const listeners = new Map<string, Set<() => void>>();

  function computeSnapshot(id: string, data: MeetingAnnotations) {
    let snapshot = data;
    const pending = pendingActions.get(id);
    if (pending) {
      for (const key of pending) snapshot = toggleActionCompleted(snapshot, key);
    }
    return snapshot;
  }

  function notify(id: string) {
    const draft = drafts.get(id);
    if (draft) draft.snapshot = computeSnapshot(id, draft.data);
    const set = listeners.get(id);
    if (set) {
      for (const listener of set) listener();
    }
  }

  async function writeDraft(id: string, draft: AnnotationDraft) {
    const { data } = draft;
    if (drafts.get(id) !== draft || data === draft.saved) return;
    await save(id, data);
    draft.saved = data;
    if (draft.migrateLegacy) {
      clearLegacyAnnotations(id, storage);
      draft.migrateLegacy = false;
    }
  }

  function persist(id: string, draft: AnnotationDraft) {
    return saves.enqueue(id, () => writeDraft(id, draft));
  }

  function release(id: string, write: boolean) {
    const pending = delayed.get(id);
    if (!pending) return;
    delayed.delete(id);
    clearTimeout(pending.timer);
    pending.finish(write);
    return pending.promise;
  }

  function scheduleTextSave(id: string) {
    const previous = delayed.get(id);
    if (previous) {
      clearTimeout(previous.timer);
      previous.timer = setTimeout(() => release(id, true), TEXT_SAVE_DELAY_MS);
      return previous.promise;
    }
    let finish: DelayedSave["finish"] = () => {};
    const promise = new Promise<void>((resolve, reject) => {
      finish = (write) => {
        const draft = drafts.get(id);
        if (write && draft) void persist(id, draft).then(resolve, reject);
        else resolve();
      };
    });
    delayed.set(id, { promise, finish, timer: setTimeout(() => release(id, true), TEXT_SAVE_DELAY_MS) });
    return promise;
  }

  function openDraft(id: string, stored: MeetingAnnotations) {
    const legacy = hasAnnotations(stored) ? EMPTY_ANNOTATIONS : readLegacyAnnotations(id, storage);
    const migrateLegacy = hasAnnotations(legacy);
    const data = migrateLegacy ? legacy : stored;
    const draft: AnnotationDraft = { data, saved: stored, snapshot: computeSnapshot(id, data), migrateLegacy };
    drafts.set(id, draft);
    return draft;
  }

  async function flush(id: string) {
    const draft = drafts.get(id);
    await (release(id, true) ?? saves.settled(id));
    while (draft && drafts.get(id) === draft && draft.data !== draft.saved) {
      await (release(id, true) ?? persist(id, draft));
    }
  }

  return {
    get: (id: string) => drafts.get(id)?.snapshot,
    subscribe(id: string, listener: () => void) {
      let set = listeners.get(id);
      if (!set) {
        set = new Set();
        listeners.set(id, set);
      }
      set.add(listener);
      return () => {
        set.delete(listener);
        if (set.size === 0) listeners.delete(id);
      };
    },
    isActionCompleted(id: string, key: string, fallback: boolean) {
      const completed = drafts.get(id)?.data.completedActions.includes(key) ?? fallback;
      return pendingActions.get(id)?.has(key) ? !completed : completed;
    },
    isActionPending: (id: string, key: string) => pendingActions.get(id)?.has(key) ?? false,
    open(id: string, stored: MeetingAnnotations) {
      if (drafts.has(id)) return;
      const draft = openDraft(id, stored);
      notify(id);
      if (draft.migrateLegacy) return persist(id, draft);
    },
    edit(id: string, update: (data: MeetingAnnotations) => MeetingAnnotations) {
      const draft = drafts.get(id);
      if (!draft) return;
      const before = draft.data;
      const after = update(before);
      if (before === after) return;
      draft.data = after;
      notify(id);
      const markerLabelOnly = before.liveMarkers !== after.liveMarkers &&
        before.liveMarkers.length === after.liveMarkers.length &&
        after.liveMarkers.every((marker, index) => {
          const prev = before.liveMarkers[index];
          return marker.id === prev.id && marker.time === prev.time && marker.tag === prev.tag && marker.createdAt === prev.createdAt;
        }) &&
        after.liveMarkers.some((marker, index) => marker.label !== before.liveMarkers[index].label);
      const textChanged = before.scratchpad !== after.scratchpad || (
        before.bookmarks !== after.bookmarks && before.bookmarks.length === after.bookmarks.length &&
        after.bookmarks.some((bookmark, index) => bookmark.note !== before.bookmarks[index].note)
      ) || markerLabelOnly;
      if (textChanged) return scheduleTextSave(id);
      return release(id, true) ?? persist(id, draft);
    },
    toggleAction({ id, key, load, toggle }: {
      id: string;
      key: string;
      load: () => Promise<MeetingAnnotations>;
      toggle: () => Promise<MeetingAnnotations>;
    }) {
      const pending = pendingActions.get(id) ?? new Set<string>();
      if (pending.has(key)) return;
      pending.add(key);
      pendingActions.set(id, pending);
      notify(id);
      release(id, true);
      return saves.enqueue(id, async () => {
        try {
          if (!drafts.has(id) && hasAnnotations(readLegacyAnnotations(id, storage))) {
            const stored = await load();
            if (!drafts.has(id)) openDraft(id, stored);
          }
          const draft = drafts.get(id);
          if (draft?.migrateLegacy) await writeDraft(id, draft);
          const stored = await toggle();
          const current = drafts.get(id);
          if (current) {
            current.data = current.data === current.saved
              ? stored
              : { ...current.data, completedActions: stored.completedActions };
            current.saved = stored;
          } else {
            drafts.set(id, { data: stored, saved: stored, snapshot: stored, migrateLegacy: false });
          }
        } finally {
          pending.delete(key);
          if (!pending.size) pendingActions.delete(id);
          notify(id);
        }
      });
    },
    replace(id: string, stored: MeetingAnnotations) {
      release(id, false);
      drafts.set(id, { data: stored, saved: stored, snapshot: computeSnapshot(id, stored), migrateLegacy: false });
      notify(id);
    },
    flush,
    async flushAll() {
      const ids = Array.from(new Set([...delayed.keys(), ...drafts.keys()]));
      const results = await Promise.allSettled(ids.map((id) => {
        const draft = drafts.get(id);
        if (!delayed.has(id) && (!draft || draft.data === draft.saved)) return Promise.resolve();
        return flush(id);
      }));
      const failed = results.find((result): result is PromiseRejectedResult => result.status === "rejected");
      if (failed) throw failed.reason;
    },
    settled(id: string) {
      release(id, true);
      return saves.settled(id);
    },
    forget(id: string) {
      release(id, false);
      drafts.delete(id);
      clearLegacyAnnotations(id, storage);
      notify(id);
    },
  };
}

export function setScratchpad(data: MeetingAnnotations, scratchpad: string): MeetingAnnotations {
  return { ...data, scratchpad };
}

export function appendScratchpadTimestamp(data: MeetingAnnotations, time: number): MeetingAnnotations {
  const separator = data.scratchpad && !data.scratchpad.endsWith("\n") ? "\n" : "";
  return setScratchpad(data, `${data.scratchpad}${separator}[${formatTimestamp(time)}] `);
}

export function toggleSegmentBookmark(data: MeetingAnnotations, segmentIndex: number, start: number, tag: AnnotationTag = "key"): MeetingAnnotations {
  const bookmarks = data.bookmarks.some((bookmark) => bookmark.segmentIndex === segmentIndex)
    ? data.bookmarks.filter((bookmark) => bookmark.segmentIndex !== segmentIndex)
    : [...data.bookmarks, { segmentIndex, start, tag, note: "", createdAt: Date.now() }];
  return { ...data, bookmarks };
}

export function setSegmentBookmarkTag(data: MeetingAnnotations, segmentIndex: number, tag: AnnotationTag): MeetingAnnotations {
  return { ...data, bookmarks: data.bookmarks.map((bookmark) => bookmark.segmentIndex === segmentIndex ? { ...bookmark, tag } : bookmark) };
}

export function setSegmentBookmarkNote(data: MeetingAnnotations, segmentIndex: number, note: string): MeetingAnnotations {
  return { ...data, bookmarks: data.bookmarks.map((bookmark) => bookmark.segmentIndex === segmentIndex ? { ...bookmark, note } : bookmark) };
}

export function addLiveMarker(data: MeetingAnnotations, time: number, tag: AnnotationTag, label: string): MeetingAnnotations {
  const id = Array.from(crypto.getRandomValues(new Uint32Array(4)), (value) => value.toString(16).padStart(8, "0")).join("");
  const marker = { id, time, tag, label: label.trim(), createdAt: Date.now() };
  return { ...data, liveMarkers: [...data.liveMarkers, marker] };
}

export function removeLiveMarker(data: MeetingAnnotations, markerId: string): MeetingAnnotations {
  return { ...data, liveMarkers: data.liveMarkers.filter((marker) => marker.id !== markerId) };
}

export function toggleActionCompleted(data: MeetingAnnotations, actionKey: string): MeetingAnnotations {
  const completedActions = data.completedActions.includes(actionKey)
    ? data.completedActions.filter((key) => key !== actionKey)
    : [...data.completedActions, actionKey];
  return { ...data, completedActions };
}

export function nearestSegmentIndex(segments: readonly { start: number; end: number }[], time: number): number {
  let index = -1;
  let distance = Infinity;
  segments.forEach((segment, i) => {
    const candidate = Math.max(segment.start - time, time - segment.end, 0);
    if (candidate < distance) {
      index = i;
      distance = candidate;
    }
  });
  return index;
}

export function filterSegments<T extends { speaker: string }>(
  segments: readonly T[],
  { speaker, onlyBookmarked, bookmarks }: { speaker: string | null; onlyBookmarked: boolean; bookmarks: readonly SegmentBookmark[] },
): { segment: T; index: number }[] {
  const marked = new Set(bookmarks.map(({ segmentIndex }) => segmentIndex));
  return segments
    .map((segment, index) => ({ segment, index }))
    .filter(({ segment, index }) => (speaker === null || segment.speaker === speaker) && (!onlyBookmarked || marked.has(index)));
}

export function allAnnotationTimes(data: MeetingAnnotations): AnnotationTime[] {
  const merged: AnnotationTime[] = [
    ...data.bookmarks.map((bookmark): AnnotationTime => ({ ...bookmark, kind: "bookmark", time: bookmark.start })),
    ...data.liveMarkers.map((marker): AnnotationTime => ({ ...marker, kind: "live" })),
  ];
  return merged.sort((a, b) => a.time - b.time || a.createdAt - b.createdAt);
}
