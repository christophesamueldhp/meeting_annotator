import type { Segment } from "../api";

export const FAILED_CLIP_TEXT = "[not transcribed]";

export function splitOffset(text: string, cursor: number): number | undefined {
  if (!Number.isInteger(cursor) || cursor <= 0 || cursor >= text.length) return;
  const left = text.slice(0, cursor);
  const right = text.slice(cursor);
  if (!left.trim() || !right.trim() || /[\uD800-\uDBFF]$/u.test(left) && /^[\uDC00-\uDFFF]/u.test(right)) return;
  return [...left].length;
}

export interface TextUndo {
  index: number;
  before: Segment;
  after: string;
}

const UNDO_LIMIT = 30;
export const EMPTY_UNDO: readonly TextUndo[] = [];

export function pushTextUndo(history: readonly TextUndo[], edit: TextUndo): readonly TextUndo[] {
  return [...history.slice(1 - UNDO_LIMIT), edit];
}

export function latestTextUndo(history: readonly TextUndo[], segments: readonly Segment[]): number {
  return history.findLastIndex(({ index, before, after }) => {
    const segment = segments[index];
    return segment !== undefined && segment.start === before.start && segment.end === before.end &&
      segment.text === after && !segment.failed;
  });
}

export type SegmentEdit = { kind: "split" | "merge" | "retry"; index: number };
export type PendingTranscriptEdit = SegmentEdit | "text";

export function remapTextUndo(history: readonly TextUndo[], { kind, index }: SegmentEdit): readonly TextUndo[] {
  const last = kind === "merge" ? index + 1 : index;
  const shift = kind === "split" ? 1 : kind === "merge" ? -1 : 0;
  return history
    .filter((entry) => entry.index < index || entry.index > last)
    .map((entry) => entry.index > last && shift !== 0 ? { ...entry, index: entry.index + shift } : entry);
}
