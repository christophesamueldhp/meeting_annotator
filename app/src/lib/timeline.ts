/** Layout of speakers over the meeting's time line: lanes, ticks, strips. All percentages are of the meeting length. */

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
  /** Position in the speakers list, which picks the colour. */
  index: number;
  /** Share of all speech time, rounded to whole percent. */
  share: number;
  spans: Span[];
}

/** One entry per slice of the meeting: the index of the speaker who talks most, or null. */
export type Strip = (number | null)[];

export interface Run {
  index: number | null;
  width: number;
}

const PALETTE_SIZE = 8;
const TICK_STEPS_S = [60, 300, 600, 1800, 3600];
const MAX_TICK_GAPS = 5;

export const speakerColor = (index: number) => `var(--spk-${index % PALETTE_SIZE})`;
/** Text colour that stays readable on `speakerColor(index)`. */
export const speakerInk = (index: number) => `var(--on-spk-${index % PALETTE_SIZE})`;

export function meetingLength(segments: TimedSegment[], duration: number): number {
  return duration > 0 ? duration : segments.reduce((max, s) => Math.max(max, s.end), 0);
}

const spoken = (segments: TimedSegment[]) => segments.reduce((sum, s) => sum + Math.max(0, s.end - s.start), 0);

/** A segment as a span clipped to the track; none when it has no length inside it. */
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

/** Index of the last segment that started at or before `t`, or -1. Segments are in time order. */
export function currentIndex(segments: { start: number }[], t: number): number {
  for (let i = segments.length - 1; i >= 0; i--) {
    if (segments[i].start <= t) return i;
  }
  return -1;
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

/** Index of the speaker whose name is the action item's owner, or null. */
export function ownerIndex(owner: string | null, names: string[]): number | null {
  const wanted = owner?.trim().toLowerCase();
  if (!wanted) return null;
  const i = names.findIndex((n) => n.trim().toLowerCase() === wanted);
  return i < 0 ? null : i;
}
