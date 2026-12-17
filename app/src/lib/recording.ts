import type { RecordingError, RecordingProblem } from "../api";
import { S } from "../strings.ts";

export interface Reaction {
  blocked: "mic" | "system" | null;
  toast: string | null;
  stop: boolean;
}

export function reactTo(problem: RecordingProblem): Reaction {
  switch (problem.kind) {
    case "mic_blocked":
      return { blocked: "mic", toast: null, stop: true };
    case "system_blocked":
      return { blocked: "system", toast: null, stop: true };
    case "mic_silent":
      return { blocked: null, toast: S.micSilent, stop: false };
    case "other":
      return { blocked: null, toast: problem.message, stop: true };
  }
}

export function recordingStartReaction(id: string, errors: RecordingError[]): Reaction | null {
  let reaction: Reaction | null = null;
  for (const error of errors) {
    if (error.id !== id) continue;
    reaction = reactTo(error.problem);
    if (reaction.stop) break;
  }
  return reaction;
}

export function isProblem(e: unknown): e is RecordingProblem {
  if (typeof e !== "object" || e === null || !("kind" in e)) return false;
  switch (e.kind) {
    case "mic_blocked":
    case "system_blocked":
    case "mic_silent":
      return true;
    case "other":
      return "message" in e && typeof e.message === "string";
    default:
      return false;
  }
}

export function annotationLoadTarget({
  recordingId,
  stopping,
  statusId,
  hasAnnotations,
  isDeleted,
}: {
  recordingId: string | undefined;
  stopping: boolean;
  statusId: string | undefined;
  hasAnnotations: (id: string) => boolean;
  isDeleted: (id: string) => boolean;
}): string | undefined {
  const candidates = [stopping ? undefined : recordingId, statusId];
  return candidates.find((id): id is string => id !== undefined && !isDeleted(id) && !hasAnnotations(id));
}
