export interface TimedSegment {
  speaker: string;
  start: number;
  end: number;
}

export interface Span {
  left: number;
  width: number;
}

export interface Lane {
  label: string;
  index: number;
  share: number;
  spans: Span[];
}

export type Strip = (number | null)[];

export interface Run {
  index: number | null;
  width: number;
}

const PALETTE_SIZE = 8;
const TICK_STEPS_S = [60, 300, 600, 1800, 3600];
const MAX_TICK_GAPS = 5;
export const MARK_SPACING_PX = 24;

export const speakerColor = (index: number) => `var(--spk-${index % PALETTE_SIZE})`;
export const speakerInk = (index: number) => `var(--on-spk-${index % PALETTE_SIZE})`;

export function meetingLength(segments: TimedSegment[], duration: number): number {
  return duration > 0 ? duration : segments.reduce((max, s) => Math.max(max, s.end), 0);
}

const spoken = (segments: TimedSegment[]) => segments.reduce((sum, s) => sum + Math.max(0, s.end - s.start), 0);

function span(s: TimedSegment, total: number): Span[] {
  const left = Math.min(100, Math.max(0, (100 * s.start) / total));
  const right = Math.min(100, (100 * s.end) / total);
  return right > left ? [{ left, width: right - left }] : [];
}

export function lanes(segments: TimedSegment[], labels: string[], duration: number): Lane[] {
  const total = meetingLength(segments, duration);
  const all = spoken(segments);
  return labels.map((label, index) => {
    const own = segments.filter((s) => s.speaker === label);
    return {
      label,
      index,
      share: all > 0 ? Math.round((100 * spoken(own)) / all) : 0,
      spans: total > 0 ? own.flatMap((s) => span(s, total)) : [],
    };
  });
}

export function ticks(duration: number): number[] {
  if (duration <= 0) return [];
  const step = TICK_STEPS_S.find((s) => Math.floor(duration / s) <= MAX_TICK_GAPS) ?? TICK_STEPS_S[TICK_STEPS_S.length - 1];
  return Array.from({ length: Math.floor(duration / step) + 1 }, (_, i) => i * step);
}

/** Pack sorted marker centers into rows with enough space for each button. */
export function markerRows(positions: readonly number[]): { rows: number[]; count: number } {
  const availableFrom: number[] = [];
  const rows = positions.map((center) => {
    const available = availableFrom.findIndex((position) => position <= center);
    const row = available === -1 ? availableFrom.length : available;
    availableFrom[row] = center + MARK_SPACING_PX;
    return row;
  });
  return { rows, count: availableFrom.length };
}

export function currentIndex(segments: readonly { start: number }[], t: number): number {
  let low = 0;
  let high = segments.length;
  while (low < high) {
    const mid = low + Math.floor((high - low) / 2);
    if (segments[mid].start <= t) low = mid + 1;
    else high = mid;
  }
  return low - 1;
}

export function segmentAtTime<T extends { start: number; end: number }>(segments: readonly T[]) {
  let latestEnd = -Infinity;
  const endThrough = segments.map((segment) => latestEnd = Math.max(latestEnd, segment.end));
  return (time: number): T | undefined => {
    let low = 0;
    let high = currentIndex(segments, time) + 1;
    const limit = high;
    while (low < high) {
      const mid = low + Math.floor((high - low) / 2);
      if (endThrough[mid] < time) low = mid + 1;
      else high = mid;
    }
    return low < limit ? segments[low] : undefined;
  };
}

export function stripRuns(strip: Strip): Run[] {
  const counts: { index: number | null; count: number }[] = [];
  for (const index of strip) {
    const last = counts[counts.length - 1];
    if (last && last.index === index) last.count += 1;
    else counts.push({ index, count: 1 });
  }
  return counts.map(({ index, count }) => ({ index, width: (100 * count) / strip.length }));
}

export function assigneeIndex(assignee: string | null, names: string[]): number | null {
  const wanted = assignee?.trim().toLowerCase();
  if (!wanted) return null;
  const i = names.findIndex((n) => n.trim().toLowerCase() === wanted);
  return i < 0 ? null : i;
}
