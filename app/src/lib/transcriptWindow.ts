const ESTIMATED_HEIGHT = 100;
const BUFFER_PX = 500;

export function transcriptOffsets(rows: readonly { index: number }[], measured: ReadonlyMap<number, number>) {
  const offsets = [0];
  for (const row of rows) offsets.push(offsets[offsets.length - 1] + (measured.get(row.index) ?? ESTIMATED_HEIGHT));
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

export interface MeasuredRow {
  index: number;
  segment: { start: number; end: number; text: string };
}

export function reconcileHeights(
  previousHeights: ReadonlyMap<number, number>,
  previousRows: readonly MeasuredRow[],
  nextRows: readonly MeasuredRow[],
): ReadonlyMap<number, number> {
  if (previousRows === nextRows || previousHeights.size === 0) return previousHeights;
  if (previousRows.length !== nextRows.length) return new Map();
  let next: Map<number, number> | undefined;
  for (let i = 0; i < nextRows.length; i += 1) {
    const prev = previousRows[i];
    const curr = nextRows[i];
    if (prev.index !== curr.index || prev.segment.start !== curr.segment.start || prev.segment.end !== curr.segment.end) {
      return new Map();
    }
    if (prev.segment.text !== curr.segment.text && previousHeights.has(curr.index)) {
      next ??= new Map(previousHeights);
      next.delete(curr.index);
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
