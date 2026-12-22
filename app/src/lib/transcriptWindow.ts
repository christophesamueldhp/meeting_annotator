const ESTIMATED_HEIGHT = 100;
const BUFFER_PX = 500;

export interface MeasuredRow {
  index: number;
  segment: { start: number; end: number; text: string };
}

export function segmentHeightKey(segment: { start: number; end: number; text: string }): string {
  return `${segment.start}:${segment.end}:${segment.text}`;
}

export function transcriptOffsets(rows: readonly MeasuredRow[], measured: ReadonlyMap<string, number>) {
  const offsets = [0];
  for (const row of rows) {
    offsets.push(offsets[offsets.length - 1] + (measured.get(segmentHeightKey(row.segment)) ?? ESTIMATED_HEIGHT));
  }
  return offsets;
}

function rowAtOffset(offsets: readonly number[], y: number) {
  let start = 0;
  let end = offsets.length - 1;
  while (start < end) {
    const mid = Math.floor((start + end) / 2);
    if (offsets[mid + 1] <= y) start = mid + 1;
    else end = mid;
  }
  return start;
}

export function reconcileHeights(
  previousHeights: ReadonlyMap<string, number>,
  previousRows: readonly MeasuredRow[],
  nextRows: readonly MeasuredRow[],
): ReadonlyMap<string, number> {
  if (previousRows === nextRows || previousHeights.size === 0) return previousHeights;
  const activeKeys = new Set(nextRows.map((row) => segmentHeightKey(row.segment)));
  let next: Map<string, number> | undefined;
  for (const key of previousHeights.keys()) {
    if (!activeKeys.has(key)) {
      next ??= new Map(previousHeights);
      next.delete(key);
    }
  }
  return next ?? previousHeights;
}

export function transcriptWindow(offsets: readonly number[], top: number, height: number) {
  const count = offsets.length - 1;
  const y = Math.min(Math.max(0, top), offsets[count] ?? 0);
  return {
    start: rowAtOffset(offsets, Math.max(0, y - BUFFER_PX)),
    end: Math.min(count, rowAtOffset(offsets, y + height + BUFFER_PX) + 1),
  };
}
