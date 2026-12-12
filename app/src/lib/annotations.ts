export type AnnotationTag = "key" | "decision" | "action" | "question";

export const ANNOTATION_TAGS: readonly AnnotationTag[] = ["key", "decision", "action", "question"];

export interface SegmentBookmark {
  segmentIndex: number;
  start: number;
  tag: AnnotationTag;
  note: string;
  createdAt: number;
}

export interface LiveMarker {
  id: string;
  time: number;
  tag: AnnotationTag;
  label: string;
  createdAt: number;
}

export interface MeetingAnnotations {
  bookmarks: SegmentBookmark[];
  liveMarkers: LiveMarker[];
  completedActions: string[];
}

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
  return isRecord(value) && isTime(value.segmentIndex) && Number.isInteger(value.segmentIndex) &&
    isTime(value.start) && isTag(value.tag) && typeof value.note === "string" && isTime(value.createdAt);
}

function isMarker(value: unknown): value is LiveMarker {
  return isRecord(value) && typeof value.id === "string" && value.id.length > 0 &&
    isTime(value.time) && isTag(value.tag) && typeof value.label === "string" && isTime(value.createdAt);
}

function entries(storage: AnnotationStorage): Record<string, unknown> {
  try {
    const raw: unknown = JSON.parse(storage.getItem(STORAGE_KEY) ?? "null");
    return isRecord(raw) ? raw : {};
  } catch {
    return {};
  }
}

export function loadAnnotations(meetingId: string, storage?: AnnotationStorage): MeetingAnnotations {
  try {
    const data = entries(storage ?? localStorage);
    const meeting = Object.hasOwn(data, meetingId) ? data[meetingId] : undefined;
    if (isRecord(meeting)) {
      return {
        bookmarks: Array.isArray(meeting.bookmarks) ? meeting.bookmarks.filter(isBookmark) : [],
        liveMarkers: Array.isArray(meeting.liveMarkers) ? meeting.liveMarkers.filter(isMarker) : [],
        completedActions: Array.isArray(meeting.completedActions)
          ? meeting.completedActions.filter((key: unknown): key is string => typeof key === "string")
          : [],
      };
    }
  } catch {
    return { bookmarks: [], liveMarkers: [], completedActions: [] };
  }
  return { bookmarks: [], liveMarkers: [], completedActions: [] };
}

export function saveAnnotations(meetingId: string, data: MeetingAnnotations, storage?: AnnotationStorage): void {
  try {
    const target = storage ?? localStorage;
    target.setItem(STORAGE_KEY, JSON.stringify({ ...entries(target), [meetingId]: data }));
  } catch {
  }
}

export function clearAnnotations(meetingId: string, storage?: AnnotationStorage): void {
  try {
    const target = storage ?? localStorage;
    const all = entries(target);
    delete all[meetingId];
    if (Object.keys(all).length) target.setItem(STORAGE_KEY, JSON.stringify(all));
    else target.removeItem(STORAGE_KEY);
  } catch {
  }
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
