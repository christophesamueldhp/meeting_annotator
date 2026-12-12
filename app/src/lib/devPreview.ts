import type { OpenDialogOptions } from "@tauri-apps/plugin-dialog";
import type {
  DraftLine, DownloadProgress, JobProgress, Level, MeetingDetail, Meta, Notes,
  PreviewAPI, PreviewEvents, RecordingError, Segment, Settings, Speaker, StoredNotes,
} from "../api";
import { addLiveMarker, loadAnnotations, saveAnnotations, setSegmentBookmarkNote, toggleSegmentBookmark } from "./annotations";

const now = Date.now();
const today = new Date(now);
today.setHours(10, 20, 0, 0);
const epoch = (ms = Date.now()) => Math.floor(ms / 1000);
const primaryId = "preview-product-sync";
const recordingId = "preview-recording";
const progressId = "preview-progress";
const failedId = "preview-failed";
const queuedId = "preview-queued";
const view = new URLSearchParams(location.search).get("view") ?? "ready";
const namedSpeakers: Speaker[] = [
  { label: "SPEAKER_00", name: "Dina Wijaya" },
  { label: "SPEAKER_01", name: "Rafi Pratama" },
  { label: "SPEAKER_02", name: "Maya Chen" },
  { label: "SPEAKER_03", name: "Bagas Putra" },
];

const lines: [speaker: number, start: number, end: number, text: string][] = [
  [0, 0, 28, "Pagi semua. Hari ini kita finalkan scope pilot onboarding. Kita mulai dari perubahan yang perlu masuk sebelum handoff hari Jumat."],
  [1, 31, 61, "The invite flow is ready for internal review. The only gap is what happens if an admin sends an invite from a different workspace."],
  [2, 65, 90, "Dari riset kemarin, peserta cukup paham langkah pertama. Mereka masih ragu apakah bisa kembali ke daftar tim setelah menutup panel."],
  [0, 96, 132, "Let's keep the first pilot to the three teams already in the research group. We can widen it once the invite metrics are stable."],
  [3, 136, 182, "Aku bisa siapkan event untuk invite sent, accepted, dan expired. Definisi yang lama masih pakai status dari email, jadi angkanya perlu dicek lagi."],
  [1, 186, 221, "Let's freeze the invite API contract this Friday. We can schedule workspace-level permissions as a follow-up, after the pilot."],
  [2, 224, 249, "Untuk email kedaluwarsa, tampilkan resend di halaman anggota. Peserta riset bilang mereka mencarinya di sana, bukan di inbox."],
  [0, 252, 291, "Agree. We'll keep the existing seven-day expiry and add a resend link in the member list. Please put both in the release notes."],
  [1, 295, 336, "I'll update the migration checklist, run it on the test workspace, and ask Maya to do one pass before the handoff."],
  [2, 340, 365, "Aku juga akan cek copy di empty state. Istilah workspace dan team masih bergantian di dua layar yang berbeda."],
  [3, 371, 423, "We should keep one chart for accepted invites and one for time to first action. If the sample is too small, let's show the count beside the rate."],
  [0, 431, 468, "Bagas, tolong bawa rancangan dashboard hari Kamis. Kita review event dan filter akun internal sebelum uji coba."],
  [2, 473, 506, "Would support need a separate view for expired invites, or can we give them read access to the existing member list?"],
  [1, 511, 566, "The existing view should be enough if we expose the timestamp and last sender. I'll check what support can see with their current role."],
  [3, 573, 625, "Kalau pakai zona waktu workspace, export harus tetap punya timestamp UTC supaya bisa dibandingkan dengan log lama."],
  [1, 629, 659, "Yes. The member list can use the workspace timezone. The downloaded report should use ISO timestamps with the offset included."],
  [0, 667, 732, "Kita tahan perubahan export sampai putaran berikutnya. Untuk pilot, support bisa menggunakan log yang sudah ada."],
  [2, 744, 798, "I can add a short note to the support guide about where to find pending invitations. Do we already have test accounts for screenshots?"],
  [3, 802, 846, "Ada dua akun dummy yang bisa dipakai. Aku kirim daftar perannya setelah meeting, supaya screenshot tidak memuat data peserta."],
  [1, 853, 916, "Let's run one end-to-end check with a real mail provider on the staging workspace. Local mail tests don't catch the delay we saw Monday."],
  [0, 923, 985, "Good. Add the dates to the pilot checklist and let me know if the Friday handoff needs more time."],
  [2, 998, 1051, "Aku ingin minta feedback satu tim dari perangkat kecil. Di uji coba sebelumnya, menu aksi sulit ditemukan saat tabel perlu digeser."],
  [3, 1056, 1114, "That will also tell us whether people can find the resend action without going back to the invite email."],
  [1, 1120, 1175, "If the resends produce duplicate events, I'll add an idempotency check to the job. We can still ship the current copy."],
  [0, 1181, 1240, "Satu hal lagi, untuk peserta pilot kita perlu satu kontak support yang jelas. Jangan arahkan mereka ke kanal umum dulu."],
  [2, 1247, 1304, "I'll write a short invite for pilot participants and include the feedback form. It can go out as soon as we have the test date."],
  [3, 1317, 1380, "Aku set laporan pertama untuk tiga hari setelah mulai. Kalau belum cukup data, kita bahas hasil kualitatif dulu."],
  [1, 1391, 1453, "The rollback stays the same. Turning off the flag hides the new actions without touching existing pending invites."],
  [0, 1465, 1519, "Please make that explicit in the handoff, along with who can turn the flag off if support sees a problem."],
  [2, 1525, 1587, "Untuk kasus akun baru, aku cek apakah halaman kosong menawarkan undangan dulu atau langsung menampilkan panduan."],
  [3, 1595, 1647, "I can compare the event names from the two entry points by Thursday. If they differ, I'll map them before the dashboard review."],
  [1, 1651, 1715, "The invite contract review is on Friday morning. I'll post the test checklist before then so everyone can leave comments."],
  [0, 1720, 1782, "Oke. Kita sudah punya scope, tanggal, dan penanggung jawabnya. Aku rangkum keputusan dan action items di catatan."],
  [2, 1789, 1843, "One last question: who owns follow-up if a pilot participant gets blocked after hours?"],
  [0, 1852, 1903, "I'll take the first escalation. If it is a permissions issue, I'll bring Rafi in and update support once it's resolved."],
  [3, 1907, 1955, "Siap. Aku tambahkan tautan dashboard dan daftar akun uji ke thread setelah kita selesai."],
];

const sampleSegments: Segment[] = lines.map(([speaker, start, end, text]) => ({ speaker: namedSpeakers[speaker].label, start, end, text }));
const sampleNotes: Notes = {
  lang: "en",
  summary: "The team agreed to pilot the revised onboarding flow with three research teams. The invite API contract will be locked on Friday. The pilot keeps the seven-day invite expiry and adds a resend action to the member list.",
  decisions: [
    "Limit the first pilot to the three teams already in the research group.",
    "Keep the seven-day invite expiry and add a resend action to the member list.",
  ],
  action_items: [
    { task: "Update the migration checklist and run the staging handoff.", assignee: "Rafi Pratama", due: "Friday" },
    { task: "Review the onboarding copy and share the pilot invite.", assignee: "Maya Chen", due: "Thursday" },
    { task: "Bring the invite dashboard draft to review.", assignee: "Bagas Putra", due: "Thursday" },
  ],
  topics: [
    { title: "Pilot scope", points: ["Three research teams", "Support escalation owned by Dina"] },
    { title: "Invite analytics", points: ["Track sent, accepted, and expired invites", "Exclude internal test accounts"] },
  ],
};

function channel<T>() {
  const handlers = new Set<(value: T) => void>();
  return {
    async subscribe(handler: (value: T) => void) {
      handlers.add(handler);
      return () => { handlers.delete(handler); };
    },
    emit(value: T) {
      for (const handler of handlers) handler(value);
    },
  };
}

const updates = channel<Meta>();
const progressEvents = channel<JobProgress>();
const levels = channel<Level>();
const drafts = channel<DraftLine>();
const notesDone = channel<string>();
const setupProgress = channel<DownloadProgress>();
const setupDone = channel<null>();
const setupCancelled = channel<null>();
const jobs = new Map<string, ReturnType<typeof setInterval>>();
const progressById = new Map<string, JobProgress>();
const notesJobs = new Map<string, ReturnType<typeof setTimeout>>();
const notesCancels = new Map<string, () => void>();
const meetings = new Map<string, MeetingDetail>();
const audioUrls = new Map<number, string>();
let missing = view === "setup";
let setupTimer: ReturnType<typeof setInterval> | undefined;
let keyStored = false;

function settingsDefaults(): Settings {
  return {
    retention: "days30", retention_notice_answered: view !== "retention", asr_lang: "en",
    glossary: ["UU PDP", "OpenRouter", "Onboarding"], mic_device: null, system_device: null, api_base_url: null, local_live_draft: true,
  };
}

let settings = settingsDefaults();

function storedNotes(notes: Notes, edited: boolean): StoredNotes {
  return { notes: structuredClone(notes), created_at: epoch(), model: "Preview", edited, outdated: false };
}

function strips(segments: Segment[], duration: number, speakers: Speaker[]) {
  return Array.from({ length: 64 }, (_, index) => {
    const time = duration * (index + 0.5) / 64;
    const segment = segments.find(({ start, end }) => start <= time && time < end);
    const speaker = speakers.findIndex(({ label }) => label === segment?.speaker);
    return speaker >= 0 ? speaker : null;
  });
}

function makeSegments(duration: number) {
  return sampleSegments.map(({ start, end, ...segment }) => ({ ...segment, start: start * duration / 1960, end: end * duration / 1960 }));
}

function detail(id: string, title: string, status: Meta["status"], created_at: number, duration_s: number, online: boolean): MeetingDetail {
  const speakers = status === "ready" ? structuredClone(namedSpeakers) : [];
  const segments = status === "ready" ? makeSegments(duration_s) : [];
  const speaker_names = Object.fromEntries(speakers.map(({ label, name }) => [label, name]));
  return {
    meta: {
      version: 1, id, title, created_at, duration_s, status, online, source: "recorded",
      original_name: null, audio_file: "preview.wav", system_audio_file: online ? "preview-system.wav" : null,
      error: status === "failed" ? "The transcription provider did not respond. You can try again using the saved audio." : null,
      num_speakers: null, speaker_names, speaker_strip: segments.length ? strips(segments, duration_s, speakers) : null,
      audio_deleted_at: null, consent_confirmed_at: created_at, can_transcribe: status !== "recording",
    },
    transcript: status === "ready" ? {
      version: 1, audio: { inputs: ["preview.wav"], duration_s },
      engine: { asr: "Preview", diarizer: "Preview" }, segments,
    } : null,
    transcript_error: null, speakers, audio_path: "", notes: status === "ready" ? storedNotes(sampleNotes, false) : null,
    notes_busy: false, audio_deletion_at: null,
  };
}

function put(meeting: MeetingDetail) {
  meetings.set(meeting.meta.id, meeting);
  updates.emit(structuredClone(meeting.meta));
  return structuredClone(meeting.meta);
}

function get(id: string) {
  const meeting = meetings.get(id);
  if (!meeting) throw new Error("This meeting is no longer available.");
  return meeting;
}

if (view !== "empty") {
  put(detail(primaryId, "Product sync · Onboarding pilot", "ready", epoch(today.getTime()), 1960, true));
  put(detail(progressId, "Design review · Invite flow", "transcribing", epoch(today.getTime() - 4500_000), 1380, true));
  put(detail("preview-support", "Support handoff", "ready", epoch(now - 86_400_000), 1260, true));
  put(detail(failedId, "Interview · Workspace admins", "failed", epoch(now - 172_800_000), 960, false));
  put(detail("preview-research", "Research playback", "ready", epoch(now - 345_600_000), 1740, false));
  put(detail("preview-recovered", "Ops stand-up", "recovered", epoch(now - 432_000_000), 460, false));
  if (view === "queued") put(detail(queuedId, "Engineering handoff", "queued", epoch(now), 640, true));
  if (view === "outdated") {
    const meeting = get(primaryId);
    if (meeting.notes) meeting.notes.outdated = true;
  }
  if (view === "no-notes") get(primaryId).notes = null;

  try {
    const seededKey = "meeting-annotator:preview-seeded:v1";
    if (!localStorage.getItem(seededKey)) {
      let annotations = loadAnnotations(primaryId);
      if (!annotations.bookmarks.length && !annotations.liveMarkers.length) {
        annotations = toggleSegmentBookmark(annotations, 3, sampleSegments[3].start);
        annotations = toggleSegmentBookmark(annotations, 5, sampleSegments[5].start, "decision");
        annotations = setSegmentBookmarkNote(annotations, 5, "Confirm Friday API freeze with Rafi");
        annotations = toggleSegmentBookmark(annotations, 8, sampleSegments[8].start, "action");
        annotations = addLiveMarker(annotations, 195, "decision", "Lock invite API contract");
        annotations = addLiveMarker(annotations, 476, "question", "Support access for expired invites");
        saveAnnotations(primaryId, annotations);
      }
      localStorage.setItem(seededKey, "1");
    }
  } catch {
  }
}

function waveUrl(duration: number) {
  const seconds = Math.max(1, Math.ceil(duration));
  const cached = audioUrls.get(seconds);
  if (cached) return cached;
  const sampleRate = 8000;
  const length = seconds * sampleRate;
  const buffer = new ArrayBuffer(44 + length);
  const bytes = new Uint8Array(buffer);
  const header = new DataView(buffer);
  const text = new TextEncoder();
  bytes.set(text.encode("RIFF"), 0);
  header.setUint32(4, 36 + length, true);
  bytes.set(text.encode("WAVEfmt "), 8);
  header.setUint32(16, 16, true);
  header.setUint16(20, 1, true);
  header.setUint16(22, 1, true);
  header.setUint32(24, sampleRate, true);
  header.setUint32(28, sampleRate, true);
  header.setUint16(32, 1, true);
  header.setUint16(34, 8, true);
  bytes.set(text.encode("data"), 36);
  header.setUint32(40, length, true);
  bytes.fill(128, 44);
  const url = URL.createObjectURL(new Blob([buffer], { type: "audio/wav" }));
  audioUrls.set(seconds, url);
  return url;
}

function publishProgress(id: string, stage: string, done: number, total: number) {
  const value: JobProgress = { kind: "progress", id, stage, done, total };
  progressById.set(id, value);
  progressEvents.emit(value);
}

if (meetings.has(progressId)) publishProgress(progressId, "transcribe", 18, 42);

function stopJob(id: string) {
  clearInterval(jobs.get(id));
  jobs.delete(id);
  progressById.delete(id);
}

function queueTranscription(meeting: MeetingDetail) {
  const id = meeting.meta.id;
  stopJob(id);
  const next = put({ ...meeting, meta: { ...meeting.meta, status: "transcribing", error: null } });
  const stages = ["load", "decode", "vad", "diarize", ...(meeting.meta.online ? ["echo"] : []), "transcribe"];
  let tick = 0;
  publishProgress(id, stages[0], 0, 0);
  jobs.set(id, setInterval(() => {
    tick += 1;
    if (tick < stages.length - 1) {
      publishProgress(id, stages[tick], 0, 0);
    } else {
      const done = Math.min(12, 3 * (tick - stages.length + 2));
      publishProgress(id, "transcribe", done, 12);
      if (done === 12) {
        stopJob(id);
        const duration = Math.max(meeting.meta.duration_s, 5);
        const ready = detail(id, meeting.meta.title, "ready", meeting.meta.created_at, duration, meeting.meta.online);
        put({ ...ready, meta: { ...ready.meta, source: meeting.meta.source, original_name: meeting.meta.original_name,
          num_speakers: meeting.meta.num_speakers }, notes: meeting.notes && { ...meeting.notes, outdated: true } });
      }
    }
  }, 680));
  return next;
}

let activeRecording: { id: string; startedAt: number } | null = null;
let recordingTimer: ReturnType<typeof setInterval> | undefined;

function simulateRecording(id: string, startedAt: number, online: boolean) {
  activeRecording = { id, startedAt };
  clearInterval(recordingTimer);
  let sample = 0;
  recordingTimer = setInterval(() => {
    sample += 1;
    const pulsing = sample % 45;
    levels.emit({ track: "mic", rms: pulsing < 23 ? 0.06 + 0.09 * Math.abs(Math.sin(sample / 3)) : 0.003 });
    if (online) levels.emit({ track: "system", rms: pulsing > 18 ? 0.052 + 0.075 * Math.abs(Math.cos(sample / 4)) : 0.002 });
    if (sample % 24 === 2) {
      const elapsed = (Date.now() - startedAt) / 1000;
      const index = Math.floor(sample / 24) % lines.length;
      drafts.emit({ track: online && index % 3 !== 0 ? "system" : "mic", start: Math.max(0, elapsed - 3), end: elapsed, text: lines[index][3] });
    }
  }, 220);
}

const previewStarted = now - 252_000;
if (view === "recording") {
  put(detail(recordingId, "Design sync · Pilot handoff", "recording", epoch(previewStarted), 0, true));
  simulateRecording(recordingId, previewStarted, true);
}

const selected = view === "empty" ? null : view === "progress" ? progressId : view === "recording" ? recordingId :
  view === "failed" ? failedId : view === "queued" ? queuedId : primaryId;

export const initialPreview = {
  selected,
  settingsOpen: view === "settings",
  recording: view === "recording" ? {
    id: recordingId, device: "Built-in Microphone", systemDevice: "System audio", live: true, startedAt: previewStarted, speakers: null,
  } : null,
};

export const demoEvents: PreviewEvents = {
  meetingUpdated: updates.subscribe,
  jobProgress: async (callback) => {
    progressById.forEach(callback);
    return progressEvents.subscribe(callback);
  },
  recordingLevel: levels.subscribe,
  liveDraft: drafts.subscribe,
  liveDraftError: channel<string>().subscribe,
  recordingError: channel<RecordingError>().subscribe,
  setupProgress: setupProgress.subscribe,
  setupDone: setupDone.subscribe,
  setupError: channel<string>().subscribe,
  setupCancelled: setupCancelled.subscribe,
  notesDone: notesDone.subscribe,
};

function updateTranscript(id: string, index: number, edit: (segment: Segment, meeting: MeetingDetail) => Segment) {
  const meeting = get(id);
  const segments = meeting.transcript?.segments;
  if (!segments?.[index]) throw new Error("This transcript segment is no longer available.");
  segments[index] = edit(segments[index], meeting);
  meeting.meta.speaker_names = Object.fromEntries(meeting.speakers.map(({ label, name }) => [label, name]));
  meeting.meta.speaker_strip = strips(segments, meeting.meta.duration_s, meeting.speakers);
  return structuredClone({ ...meeting, audio_path: waveUrl(meeting.meta.duration_s) });
}

export const demoApi: PreviewAPI = {
  setupStatus: async () => missing ? [{ key: "preview-diarizer", label: "Speaker separation" }] : [],
  downloadModels: async () => {
    clearInterval(setupTimer);
    let done = 0;
    const total = 80_000_000;
    setupTimer = setInterval(() => {
      done += 10_000_000;
      setupProgress.emit({ key: "preview-diarizer", label: "Speaker separation", done, total });
      if (done === total) {
        clearInterval(setupTimer);
        missing = false;
        setupDone.emit(null);
      }
    }, 350);
  },
  cancelDownload: async () => {
    clearInterval(setupTimer);
    setupCancelled.emit(null);
  },
  processingInfo: async () => {
    const credentials = { api_key_stored: keyStored, api_key_source: keyStored ? "keychain" : "none" } satisfies Pick<Awaited<ReturnType<PreviewAPI["processingInfo"]>>, "api_key_stored" | "api_key_source">;
    if (!settings.api_base_url) return { provider: "Local", ...credentials };
    const host = new URL(settings.api_base_url).host;
    if (host === "openrouter.ai") return { provider: "OpenRouter", ...credentials };
    return { provider: "Self-hosted", host, ...credentials };
  },
  listMeetings: async () => Array.from(meetings.values(), ({ meta }) => structuredClone(meta)),
  getMeeting: async (id) => {
    const meeting = get(id);
    return structuredClone({ ...meeting, audio_path: meeting.meta.audio_deleted_at === null ? waveUrl(meeting.meta.duration_s) : "" });
  },
  meetingStrips: async () => Object.fromEntries(Array.from(meetings.values()).flatMap(({ meta }) => meta.speaker_strip ? [[meta.id, meta.speaker_strip]] : [])),
  startRecording: async (title, mode, consentConfirmed) => {
    if (!consentConfirmed || activeRecording) throw new Error("Recording requires participant consent and an available recorder.");
    const id = crypto.randomUUID();
    const startedAt = Date.now();
    const online = mode === "online";
    const meta = put(detail(id, title, "recording", epoch(startedAt), 0, online));
    simulateRecording(id, startedAt, online);
    return { meta, device: "Built-in Microphone", system_device: online ? "System audio" : null, live: settings.local_live_draft };
  },
  stopRecording: async (numSpeakers) => {
    if (!activeRecording) return null;
    const { id, startedAt } = activeRecording;
    activeRecording = null;
    clearInterval(recordingTimer);
    const meeting = get(id);
    return queueTranscription({ ...meeting, meta: { ...meeting.meta, duration_s: Math.max(5, epoch() - epoch(startedAt)), num_speakers: numSpeakers } });
  },
  importAudio: async (path) => {
    const meeting = detail(crypto.randomUUID(), path.replace(/\.[^.]+$/, ""), "transcribing", epoch(), 640, false);
    meeting.meta.source = "imported";
    meeting.meta.original_name = path;
    return queueTranscription(meeting);
  },
  transcribe: async (id, numSpeakers) => {
    const meeting = get(id);
    return queueTranscription({ ...meeting, meta: { ...meeting.meta, num_speakers: numSpeakers } });
  },
  cancelJob: async (id) => {
    stopJob(id);
    const meeting = get(id);
    put({ ...meeting, meta: { ...meeting.meta, status: "cancelled" } });
  },
  renameMeeting: async (id, title) => {
    const meeting = get(id);
    return put({ ...meeting, meta: { ...meeting.meta, title } });
  },
  renameSpeaker: async (id, label, name) => {
    const meeting = get(id);
    meeting.speakers = meeting.speakers.map((speaker) => speaker.label === label ? { ...speaker, name } : speaker);
    meeting.meta.speaker_names[label] = name;
    put(meeting);
    return structuredClone({ ...meeting, audio_path: waveUrl(meeting.meta.duration_s) });
  },
  moveSegment: async (id, index, label) => updateTranscript(id, index, (segment, meeting) => {
    const speaker = label ?? `SPEAKER_${meeting.speakers.length}`;
    if (!label) meeting.speakers.push({ label: speaker, name: `Speaker ${meeting.speakers.length + 1}` });
    return { ...segment, speaker };
  }),
  editSegmentText: async (id, index, text) => updateTranscript(id, index, (segment) => ({ ...segment, text })),
  deleteMeeting: async (id) => { stopJob(id); meetings.delete(id); },
  deleteAudio: async (id) => {
    const meeting = get(id);
    return put({ ...meeting, meta: { ...meeting.meta, audio_deleted_at: epoch(), can_transcribe: false } });
  },
  getSettings: async () => structuredClone(settings),
  setRetention: async (retention) => { settings = { ...settings, retention }; return structuredClone(settings); },
  saveSettings: async (next) => { settings = structuredClone(next); return structuredClone(settings); },
  setApiKey: async () => { keyStored = true; },
  clearApiKey: async () => { keyStored = false; },
  listAudioDevices: async () => ({
    inputs: [{ name: "Built-in Microphone", is_default: true, supports_input: true }, { name: "USB Microphone", is_default: false, supports_input: true }],
    outputs: [{ name: "System audio", is_default: true, supports_input: false }, { name: "Headphones", is_default: false, supports_input: false }],
  }),
  retentionNoticeCounts: async () => ({ days7: 0, days30: 0, days90: 0, never: 0 }),
  answerRetentionNotice: async (retention) => {
    settings = { ...settings, retention, retention_notice_answered: true };
    return structuredClone(settings);
  },
  exportMeeting: async (id) => { get(id); },
  generateNotes: (id, lang) => {
    const meeting = get(id);
    meeting.notes_busy = true;
    return new Promise((resolve, reject) => {
      notesCancels.set(id, () => reject("cancelled"));
      notesJobs.set(id, setTimeout(() => {
        meeting.notes_busy = false;
        meeting.notes = storedNotes({ ...sampleNotes, lang }, false);
        notesJobs.delete(id);
        notesCancels.delete(id);
        resolve(structuredClone(meeting.notes));
        notesDone.emit(id);
      }, 1300));
    });
  },
  cancelNotes: async (id) => {
    clearTimeout(notesJobs.get(id));
    notesJobs.delete(id);
    get(id).notes_busy = false;
    notesCancels.get(id)?.();
    notesCancels.delete(id);
    notesDone.emit(id);
  },
  saveNotes: async (id, notes) => {
    const meeting = get(id);
    meeting.notes = storedNotes(notes, true);
    return structuredClone(meeting.notes);
  },
  openMicSettings: async () => {},
  openSystemAudioSettings: async () => {},
  openLogsFolder: async () => {},
};

export function openDemoAudioFile(options: OpenDialogOptions): Promise<string | null> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = options.filters?.flatMap(({ extensions }) => extensions.map((extension) => `.${extension}`)).join(",") ?? "audio/*";
    input.addEventListener("change", () => resolve(input.files?.item(0)?.name ?? null), { once: true });
    input.addEventListener("cancel", () => resolve(null), { once: true });
    input.click();
  });
}
