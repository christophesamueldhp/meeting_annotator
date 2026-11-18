import type { Status } from "../api";

export type Pane = "mic-blocked" | "system-blocked" | "empty" | "recording" | "recording-elsewhere" | "progress" | "transcript" | "status";

interface View {
  micBlocked: boolean;
  systemBlocked: boolean;
  /** The selected meeting, if any. */
  meta: { id: string; status: Status } | undefined;
  /** The meeting this window is recording, if any. */
  recordingId: string | null;
}

/**
 * Which pane the main area shows. The order is the rule: a blocked permission comes before
 * everything, and the recording this window started comes before the stored status.
 */
export function choosePane({ micBlocked, systemBlocked, meta, recordingId }: View): Pane {
  if (micBlocked) return "mic-blocked";
  if (systemBlocked) return "system-blocked";
  if (!meta) return "empty";
  if (recordingId === meta.id) return "recording";
  switch (meta.status) {
    case "recording":
      return "recording-elsewhere";
    case "queued":
    case "transcribing":
      return "progress";
    case "ready":
      return "transcript";
    default:
      return "status";
  }
}
