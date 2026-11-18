import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Status = "recording" | "recovered" | "queued" | "transcribing" | "ready" | "failed" | "cancelled";

export interface Meta {
  version: number;
  id: string;
  title: string;
  created_at: number;
  duration_s: number;
  source: "recorded" | "imported";
  original_name: string | null;
  audio_file: string;
  status: Status;
  error: string | null;
  num_speakers: number | null;
  speaker_names: Record<string, string>;
  /** Unix seconds; set once the audio files were removed. The transcript and notes stay. */
  audio_deleted_at: number | null;
  /** Unix seconds; when the user confirmed the participants were told about the recording. */
  consent_confirmed_at: number | null;
  /** Recorded with a system-audio track for the remote participants. */
  online: boolean;
  /** False once the audio was deleted: a final pass needs it. */
  can_transcribe: boolean;
}

export interface Segment {
  speaker: string;
  start: number;
  end: number;
  text: string;
  /** The clip could not be transcribed; `text` holds a marker. */
  failed?: boolean;
}

export interface Transcript {
  version: number;
  audio: { inputs: string[]; duration_s: number };
  engine: { asr: string; diarizer: string };
  segments: Segment[];
}

export interface Speaker {
  label: string;
  name: string;
}

export type NotesLang = "id" | "en";

export interface ActionItem {
  task: string;
  owner: string | null;
  due: string | null;
}

export interface Topic {
  title: string;
  points: string[];
}

export interface Notes {
  lang: NotesLang;
  summary: string;
  decisions: string[];
  action_items: ActionItem[];
  topics: Topic[];
}

export interface StoredNotes {
  notes: Notes;
  model: string;
  created_at: number;
  edited: boolean;
  /** Written from an earlier transcript; left out of exports until regenerated. */
  outdated: boolean;
}

export interface MeetingDetail {
  meta: Meta;
  transcript: Transcript | null;
  /** Why the stored transcript could not be read. */
  transcript_error: string | null;
  speakers: Speaker[];
  audio_path: string;
  notes: StoredNotes | null;
  /** Notes are being generated, possibly by a request made before the meeting was reopened. */
  notes_busy: boolean;
}

export type Retention = "days7" | "days30" | "days90" | "never";

/** Days the audio of a meeting is kept; `null` for never deleting it. */
export const RETENTION_DAYS: Record<Retention, number | null> = { days7: 7, days30: 30, days90: 90, never: null };

export interface Settings {
  retention: Retention;
  /** No audio is deleted automatically until the first-launch notice was answered. */
  retention_notice_answered: boolean;
}

export interface MissingModel {
  key: string;
  label: string;
}

export interface DownloadProgress {
  key: string;
  label: string;
  done: number;
  total: number | null;
}

export interface JobProgress {
  kind: "progress";
  id: string;
  stage: string;
  done: number;
  total: number;
}

export type ExportFormat = "markdown" | "json" | "docx";

export type RecordingMode = "in-person" | "online";
export type Track = "mic" | "system";

export interface RecordingStarted {
  meta: Meta;
  device: string;
  system_device: string | null;
  /** Whether live-draft events will arrive (OpenRouter engine only). */
  live: boolean;
}

export interface Level {
  track: Track;
  rms: number;
}

export interface DraftLine {
  track: Track;
  start: number;
  end: number;
  text: string;
}

/** Error text `start_recording` returns when macOS blocks the microphone. */
export const PERMISSION_DENIED = "microphone-permission-denied";
/** Recording warning: the microphone is silent while system audio arrives; the recording goes on. */
export const MIC_SILENT = "microphone-silent";
/** Error text when macOS blocks system-audio recording. */
export const SYSTEM_PERMISSION_DENIED = "system-audio-permission-denied";

export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return String(e);
}

export const api = {
  setupStatus: () => invoke<MissingModel[]>("setup_status"),
  downloadModels: () => invoke<void>("download_models"),
  listMeetings: () => invoke<Meta[]>("list_meetings"),
  getMeeting: (id: string) => invoke<MeetingDetail>("get_meeting", { id }),
  meetingStrips: () => invoke<Record<string, (number | null)[]>>("meeting_strips"),
  startRecording: (title: string, mode: RecordingMode) =>
    invoke<RecordingStarted>("start_recording", { title, mode }),
  stopRecording: (numSpeakers: number | null) => invoke<Meta | null>("stop_recording", { numSpeakers }),
  importAudio: (path: string) => invoke<Meta>("import_audio", { path }),
  transcribe: (id: string, numSpeakers: number | null) => invoke<Meta>("transcribe", { id, numSpeakers }),
  cancelJob: (id: string) => invoke<void>("cancel_job", { id }),
  renameMeeting: (id: string, title: string) => invoke<Meta>("rename_meeting", { id, title }),
  renameSpeaker: (id: string, label: string, name: string) =>
    invoke<MeetingDetail>("rename_speaker", { id, label, name }),
  moveSegment: (id: string, index: number, label: string | null) =>
    invoke<MeetingDetail>("move_segment", { id, index, label }),
  editSegmentText: (id: string, index: number, text: string) =>
    invoke<MeetingDetail>("edit_segment_text", { id, index, text }),
  deleteMeeting: (id: string) => invoke<void>("delete_meeting", { id }),
  deleteAudio: (id: string) => invoke<Meta>("delete_audio", { id }),
  getSettings: () => invoke<Settings>("get_settings"),
  setRetention: (retention: Retention) => invoke<Settings>("set_retention", { retention }),
  retentionNoticeCounts: () => invoke<Record<Retention, number>>("retention_notice_counts"),
  answerRetentionNotice: (retention: Retention) => invoke<Settings>("answer_retention_notice", { retention }),
  exportMeeting: (id: string, format: ExportFormat, path: string) =>
    invoke<void>("export_meeting", { id, format, path }),
  generateNotes: (id: string, lang: NotesLang) => invoke<StoredNotes>("generate_notes", { id, lang }),
  saveNotes: (id: string, notes: Notes) => invoke<StoredNotes>("save_notes", { id, notes }),
  openMicSettings: () => invoke<void>("open_mic_settings"),
  openSystemAudioSettings: () => invoke<void>("open_system_audio_settings"),
};

type Handler<T> = (value: T) => void;

/** Event names match the constants in `commands.rs`. */
export const events = {
  meetingUpdated: (cb: Handler<Meta>) => listen<Meta>("meeting-updated", (e) => cb(e.payload)),
  jobProgress: (cb: Handler<JobProgress>) => listen<JobProgress>("job-progress", (e) => cb(e.payload)),
  recordingLevel: (cb: Handler<Level>) => listen<Level>("recording-level", (e) => cb(e.payload)),
  liveDraft: (cb: Handler<DraftLine>) => listen<DraftLine>("live-draft", (e) => cb(e.payload)),
  liveDraftError: (cb: Handler<string>) => listen<string>("live-draft-error", (e) => cb(e.payload)),
  recordingError: (cb: Handler<string>) => listen<string>("recording-error", (e) => cb(e.payload)),
  setupProgress: (cb: Handler<DownloadProgress>) =>
    listen<DownloadProgress>("setup-progress", (e) => cb(e.payload)),
  setupDone: (cb: Handler<null>) => listen<null>("setup-done", (e) => cb(e.payload)),
  setupError: (cb: Handler<string>) => listen<string>("setup-error", (e) => cb(e.payload)),
  /** Payload: the meeting id, once its notes generation has ended (saved or failed). */
  notesDone: (cb: Handler<string>) => listen<string>("notes-done", (e) => cb(e.payload)),
};
