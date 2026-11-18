const DAY = 86_400;

/** Whole days until `deletionAt` (unix seconds, set by the backend); 0 once it has passed. */
export function daysUntilAudioDeletion(deletionAt: number, now: number): number {
  return Math.max(0, Math.ceil((deletionAt - now) / DAY));
}
