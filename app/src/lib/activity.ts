import type { Span } from "./timeline.ts";

/** A second counts as speech when its loudest level reaches this RMS. */
export const ACTIVE_RMS = 0.02;
const BARS = 5;
/** Speech RMS is usually below 0.25, so levels are scaled up. */
const LEVEL_GAIN = 4;

/** Loudest RMS per whole second since the recording started; returns the same array when nothing changes. */
export function addSample(buckets: number[], elapsedS: number, rms: number): number[] {
  const i = Math.floor(elapsedS);
  if (i < 0) return buckets;
  const grows = buckets.length <= i;
  if (!grows && rms <= buckets[i]) return buckets;
  const next = grows ? [...buckets, ...new Array<number>(i + 1 - buckets.length).fill(0)] : buckets.slice();
  next[i] = Math.max(next[i], rms);
  return next;
}

/** Runs of active seconds as spans over the elapsed time, in percent. */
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
