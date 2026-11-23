import type { Status } from "../api";

export type Pane = "mic-blocked" | "system-blocked" | "empty" | "recording" | "recording-elsewhere" | "progress" | "transcript" | "status";

interface View {
  micBlocked: boolean;
  systemBlocked: boolean;
  meta: { id: string; status: Status } | undefined;
  recordingId: string | null;
}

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
