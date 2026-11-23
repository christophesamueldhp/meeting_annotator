import type { Span } from "./timeline.ts";

export const ACTIVE_RMS = 0.02;
const BARS = 5;
const LEVEL_GAIN = 4;

export function addSample(buckets: number[], elapsedS: number, rms: number): number[] {
  const i = Math.floor(elapsedS);
  if (i < 0) return buckets;
  const grows = buckets.length <= i;
  if (!grows && rms <= buckets[i]) return buckets;
  const next = grows ? [...buckets, ...new Array<number>(i + 1 - buckets.length).fill(0)] : buckets.slice();
  next[i] = Math.max(next[i], rms);
  return next;
}

export function activitySpans(buckets: number[], elapsedS: number): Span[] {
  if (elapsedS <= 0) return [];
  const spans: Span[] = [];
  let start = -1;
  for (let i = 0; i <= buckets.length; i++) {
    const active = i < buckets.length && buckets[i] >= ACTIVE_RMS;
    if (active && start < 0) start = i;
    if (!active && start >= 0) {
      const end = Math.min(i, elapsedS);
      if (end > start) spans.push({ left: (100 * start) / elapsedS, width: (100 * (end - start)) / elapsedS });
      start = -1;
    }
  }
  return spans;
}

export function litBars(rms: number): number {
  return Math.ceil(Math.min(1, rms * LEVEL_GAIN) * BARS);
}
