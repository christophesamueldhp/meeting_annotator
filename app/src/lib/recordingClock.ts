import type { RecordingPause } from "../api";

export type RecordingClock = { elapsedS: number } & (
  | { kind: "running"; resumedAtMs: number }
  | { kind: "paused" }
);

export function recordingClock({ paused, elapsed_s }: RecordingPause, nowMs = performance.now()): RecordingClock {
  return paused ? { kind: "paused", elapsedS: elapsed_s } : { kind: "running", elapsedS: elapsed_s, resumedAtMs: nowMs };
}

export function activeElapsed(clock: RecordingClock, nowMs = performance.now()): number {
  return clock.elapsedS + (clock.kind === "paused" ? 0 : Math.max(0, nowMs - clock.resumedAtMs) / 1000);
}
