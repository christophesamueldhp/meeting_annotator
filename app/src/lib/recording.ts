import type { RecordingProblem } from "../api";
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

export function isProblem(e: unknown): e is RecordingProblem {
  return typeof e === "object" && e !== null && "kind" in e;
}
