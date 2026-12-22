import { Channel, convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface DialogFilter {
  name: string;
  extensions: string[];
}

export interface OpenFileOptions {
  title?: string;
  filters?: DialogFilter[];
  multiple?: false;
  directory?: false;
}

export interface SaveFileOptions {
  title?: string;
  defaultPath?: string;
  filters?: DialogFilter[];
}

export type Status = "recording" | "recovered" | "queued" | "transcribing" | "ready" | "failed" | "cancelled";

export interface Meta {
  version: number;
  id: string;
  title: string;
  tags: string[];
  created_at: number;
  duration_s: number;
  source: "recorded" | "imported";
  original_name: string | null;
  audio_file: string;
  system_audio_file: string | null;
  status: Status;
  error: string | null;
  num_speakers: number | null;
  speaker_names: Record<string, string>;
  speaker_strip: (number | null)[] | null;
  audio_deleted_at: number | null;
  consent_confirmed_at: number | null;
  online: boolean;
  can_transcribe: boolean;
}

export interface MeetingList {
  meetings: Meta[];
  annotation_counts: Record<string, number>;
}

export interface Segment {
  speaker: string;
  start: number;
  end: number;
  text: string;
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

export type NoteTemplate = "general" | "standup" | "one_on_one" | "client_discovery" | "tech_review" | "executive_brief";

export interface ActionItem {
  task: string;
  assignee: string | null;
  due: string | null;
  sources: number[];
}

export interface Topic {
  title: string;
  points: string[];
  sources: number[];
}

export interface Notes {
  lang: NotesLang;
  template: NoteTemplate;
  summary: string;
  decisions: string[];
  decision_sources: number[][];
  action_items: ActionItem[];
  topics: Topic[];
}

export interface StoredNotes {
  notes: Notes;
  model: string;
  created_at: number;
  edited: boolean;
  outdated: boolean;
  redacted_items: number;
  focus: string | null;
}

export type AnnotationTag = "key" | "decision" | "action" | "question";

export type SearchKind = "title" | "speaker" | "transcript" | "notes" | "scratchpad" | "marker" | "bookmark";

export interface SearchHit {
  meeting_id: string;
  meeting_title: string;
  created_at: number;
  kind: SearchKind;
  snippet: string;
  speaker: string | null;
  timestamp_s: number | null;
  segment_index: number | null;
  tag: AnnotationTag | null;
}

export interface InboxActionItem {
  meeting_id: string;
  meeting_title: string;
  created_at: number;
  action_key: string;
  task: string;
  assignee: string | null;
  due: string | null;
  completed: boolean;
  timestamp_s: number | null;
  segment_index: number | null;
}

export interface QaCitation {
  meeting_id: string;
  meeting_title: string;
  speaker: string | null;
  timestamp_s: number | null;
  segment_index: number | null;
  quote: string;
}

export interface QaAnswer {
  answer: string;
  citations: QaCitation[];
  model: string;
  searched_meetings: number;
  redacted_items: number;
}

export interface SegmentBookmark {
  segmentIndex: number;
  start: number;
  tag: AnnotationTag;
  note: string;
  createdAt: number;
}

export interface LiveMarker {
  id: string;
  time: number;
  tag: AnnotationTag;
  label: string;
  createdAt: number;
}

export interface MeetingAnnotations {
  bookmarks: SegmentBookmark[];
  liveMarkers: LiveMarker[];
  completedActions: string[];
  scratchpad: string;
}

export interface MeetingDetail {
  meta: Meta;
  transcript: Transcript | null;
  transcript_error: string | null;
  speakers: Speaker[];
  audio_path: string;
  notes: StoredNotes | null;
  notes_busy: boolean;
  annotations: MeetingAnnotations;
  audio_deletion_at: number | null;
}

export type Retention = "days7" | "days30" | "days90" | "never";
export type AsrLang = NotesLang | "auto";
export type AsrProvider = "auto" | "local" | "openai" | "openrouter" | "custom";
export type NotesProviderChoice = "auto" | "openai" | "openrouter" | "custom";

export interface EnvProviderStatus {
  openai_key: boolean;
  openrouter_key: boolean;
  custom_key: boolean;
  custom_base_url: string | null;
}

export interface Settings {
  retention: Retention;
  retention_notice_answered: boolean;
  asr_lang: AsrLang;
  mic_device: string | null;
  system_device: string | null;
  redact_pii_for_cloud: boolean;
  redaction_terms: string[];
  local_live_draft: boolean;
  automatic_notes: boolean;
  asr_provider: AsrProvider;
  asr_model: string | null;
  notes_provider: NotesProviderChoice;
  notes_model: string | null;
  custom_base_url: string | null;
  openai_api_key: string | null;
  openrouter_api_key: string | null;
  custom_api_key: string | null;
}

export interface AudioDeviceInfo {
  name: string;
  is_default: boolean;
  supports_input: boolean;
}

export interface AudioDevices {
  inputs: AudioDeviceInfo[];
  outputs: AudioDeviceInfo[];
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

export type ExportFormat = "markdown" | "json" | "docx" | "html";

export type RecordingMode = "in-person" | "online";
export type Track = "mic" | "system";

export interface RecordingStarted {
  meta: Meta;
  device: string;
  system_device: string | null;
  live: boolean;
  elapsed_s: number;
}

export interface RecordingPause {
  paused: boolean;
  elapsed_s: number;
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

export type RecordingProblem =
  | { kind: "mic_blocked" }
  | { kind: "system_blocked" }
  | { kind: "mic_silent" }
  | { kind: "other"; message: string };

export interface RecordingError {
  id: string;
  problem: RecordingProblem;
}

export type ProcessingInfo =
  | { provider: "Local" }
  | { provider: "OpenAI" }
  | { provider: "OpenRouter" }
  | { provider: "Self-hosted"; host: string };

export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return String(e);
}

const nativeApi = {
  setupStatus: () => invoke<MissingModel[]>("setup_status"),
  downloadModels: () => invoke<void>("download_models"),
  cancelDownload: () => invoke<void>("cancel_download"),
  notesDestination: () => invoke<string | null>("notes_destination"),
  processingInfo: () => invoke<ProcessingInfo>("processing_info"),
  envProviderStatus: () => invoke<EnvProviderStatus>("env_provider_status"),
  listMeetings: () => invoke<MeetingList>("list_meetings"),
  searchMeetings: (query: string, limit?: number) => invoke<SearchHit[]>("search_meetings", { query, limit }),
  listActionItems: () => invoke<InboxActionItem[]>("list_action_items"),
  askMeetings: (question: string, meetingId: string | null, onDraft?: (text: string) => void) => {
    let settled = false;
    const channel = new Channel<string>((draft) => {
      if (!settled && typeof draft === "string") onDraft?.(draft);
    });
    return invoke<QaAnswer>("ask_meetings", { question, meetingId, onDraft: channel }).finally(() => {
      settled = true;
    });
  },
  cancelAsk: () => invoke<void>("cancel_ask"),
  toggleMeetingAction: (id: string, actionKey: string) =>
    invoke<MeetingAnnotations>("toggle_meeting_action", { id, actionKey }),
  getMeeting: (id: string) => invoke<MeetingDetail>("get_meeting", { id }),
  getAnnotations: (id: string) => invoke<MeetingAnnotations>("get_annotations", { id }),
  meetingStrips: () => invoke<Record<string, (number | null)[]>>("meeting_strips"),
  startRecording: (title: string, mode: RecordingMode, consentConfirmed: boolean) =>
    invoke<RecordingStarted>("start_recording", { title, mode, consentConfirmed }),
  pauseRecording: () => invoke<RecordingPause>("pause_recording"),
  resumeRecording: () => invoke<RecordingPause>("resume_recording"),
  setMiniHud: (enabled: boolean) => invoke<boolean>("set_mini_hud", { enabled }),
  stopRecording: (numSpeakers: number | null) => invoke<Meta | null>("stop_recording", { numSpeakers }),
  importAudio: (path: string) => invoke<Meta>("import_audio", { path }),
  importTranscript: (path: string) => invoke<Meta>("import_transcript", { path }),
  transcribe: (id: string, numSpeakers: number | null) => invoke<Meta>("transcribe", { id, numSpeakers }),
  cancelJob: (id: string) => invoke<void>("cancel_job", { id }),
  renameMeeting: (id: string, title: string) => invoke<Meta>("rename_meeting", { id, title }),
  setMeetingTags: (id: string, tags: string[]) => invoke<Meta>("set_meeting_tags", { id, tags }),
  renameSpeaker: (id: string, label: string, name: string) =>
    invoke<MeetingDetail>("rename_speaker", { id, label, name }),
  moveSegment: (id: string, index: number, label: string | null) =>
    invoke<MeetingDetail>("move_segment", { id, index, label }),
  editSegmentText: (id: string, index: number, text: string, restoreFailed = false) =>
    invoke<MeetingDetail>("edit_segment_text", { id, index, text, restoreFailed }),
  splitSegment: (id: string, index: number, splitAt: number) =>
    invoke<MeetingDetail>("split_segment", { id, index, splitAt }),
  mergeSegment: (id: string, index: number) =>
    invoke<MeetingDetail>("merge_segment", { id, index }),
  retrySegment: (id: string, index: number, hint: string | null = null) =>
    invoke<MeetingDetail>("retry_segment", { id, index, hint }),
  deleteMeeting: (id: string) => invoke<void>("delete_meeting", { id }),
  deleteAudio: (id: string) => invoke<Meta>("delete_audio", { id }),
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  listAudioDevices: () => invoke<AudioDevices>("list_audio_devices"),
  retentionNoticeCounts: () => invoke<Record<Retention, number>>("retention_notice_counts"),
  answerRetentionNotice: (retention: Retention) => invoke<Settings>("answer_retention_notice", { retention }),
  exportMeeting: (id: string, format: ExportFormat, path: string) =>
    invoke<void>("export_meeting", { id, format, path }),
  exportAudioClip: (id: string, index: number, path: string) =>
    invoke<void>("export_audio_clip", { id, index, path }),
  exportActionItemsIcs: (path: string, meetingId: string | null) =>
    invoke<number>("export_action_items_ics", { path, meetingId }),
  generateNotes: (id: string, lang: NotesLang, template: NoteTemplate, focus: string | null, generation: "automatic" | "create" | "replace", consent: string) =>
    invoke<StoredNotes>("generate_notes", { id, lang, template, focus, request: { generation, consent } }),
  cancelNotes: (id: string) => invoke<void>("cancel_notes", { id }),
  saveNotes: (id: string, notes: Notes) => invoke<StoredNotes>("save_notes", { id, notes }),
  saveAnnotations: (id: string, annotations: MeetingAnnotations) =>
    invoke<void>("save_annotations", { id, annotations }),
  openMicSettings: () => invoke<void>("open_mic_settings"),
  openSystemAudioSettings: () => invoke<void>("open_system_audio_settings"),
  openLogsFolder: () => invoke<void>("open_logs_folder"),
  pickOpenFile: (options?: OpenFileOptions) =>
    invoke<string | null>("pick_open_file", { title: options?.title ?? null, filters: options?.filters ?? null }),
  pickSaveFile: (options?: SaveFileOptions) =>
    invoke<string | null>("pick_save_file", {
      title: options?.title ?? null,
      defaultPath: options?.defaultPath ?? null,
      filters: options?.filters ?? null,
    }),
};

type Handler<T> = (value: T) => void;

const nativeEvents = {
  meetingUpdated: (cb: Handler<Meta>) => listen<Meta>("meeting-updated", (e) => cb(e.payload)),
  jobProgress: (cb: Handler<JobProgress>) => listen<JobProgress>("job-progress", (e) => cb(e.payload)),
  recordingLevel: (cb: Handler<Level>) => listen<Level>("recording-level", (e) => cb(e.payload)),
  liveDraft: (cb: Handler<DraftLine>) => listen<DraftLine>("live-draft", (e) => cb(e.payload)),
  liveDraftError: (cb: Handler<string>) => listen<string>("live-draft-error", (e) => cb(e.payload)),
  recordingError: (cb: Handler<RecordingError>) => listen<RecordingError>("recording-error", (e) => cb(e.payload)),
  setupProgress: (cb: Handler<DownloadProgress>) =>
    listen<DownloadProgress>("setup-progress", (e) => cb(e.payload)),
  setupDone: (cb: Handler<null>) => listen<null>("setup-done", (e) => cb(e.payload)),
  setupError: (cb: Handler<string>) => listen<string>("setup-error", (e) => cb(e.payload)),
  setupCancelled: (cb: Handler<null>) => listen<null>("setup-cancelled", (e) => cb(e.payload)),
  notesDone: (cb: Handler<string>) => listen<string>("notes-done", (e) => cb(e.payload)),
};

export type PreviewAPI = typeof nativeApi;
export type PreviewEvents = typeof nativeEvents;

const preview = import.meta.env.DEV && typeof window !== "undefined" && !("__TAURI_INTERNALS__" in window)
  ? await import("./lib/devPreview")
  : undefined;

export const api = preview?.demoApi ?? nativeApi;
export const events = preview?.demoEvents ?? nativeEvents;
export const initialPreview = preview?.initialPreview;
export const openAudioFile = (options?: OpenFileOptions) =>
  preview ? preview.openDemoAudioFile(options) : nativeApi.pickOpenFile(options);
export const saveExportFile = (options?: SaveFileOptions) =>
  preview ? Promise.resolve(options?.defaultPath ?? null) : nativeApi.pickSaveFile(options);
export const audioSource = preview ? (path: string) => path : convertFileSrc;
