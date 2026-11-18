const DAY = 86_400;

/** Whole days until the audio of a meeting is due for deletion; 0 once the period has passed. */
export function daysUntilAudioDeletion(createdAt: number, retentionDays: number, now: number): number {
  return Math.max(0, Math.ceil((createdAt + retentionDays * DAY - now) / DAY));
}
