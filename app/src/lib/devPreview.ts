import type {
  DraftLine, DownloadProgress, EnvProviderStatus, InboxActionItem, JobProgress, Level, MeetingDetail, Meta, Notes, NoteTemplate,
  OpenFileOptions, PreviewAPI, PreviewEvents, ProcessingInfo, QaAnswer, QaCitation, RecordingError, RecordingPause, SearchHit, SearchKind, Segment, Settings, Speaker, StoredNotes,
} from "../api";
import { S } from "../strings.ts";
import {
  addLiveMarker, annotationCount, EMPTY_ANNOTATIONS, hasAnnotations, readLegacyAnnotations,
  setScratchpad, setSegmentBookmarkNote, toggleActionCompleted, toggleSegmentBookmark,
} from "./annotations.ts";
import { keyedActions } from "./noteItems.ts";
import { activeElapsed, recordingClock, type RecordingClock } from "./recordingClock.ts";
import { parseMeetingQuery } from "./search.ts";
import { cleanRedactionTerms, normalizeOptionalText, normalizeProviderSettings } from "./settings.ts";
import { foldSearchText, matchesMeetingTags, normalizeTags } from "./tags.ts";
import { FAILED_CLIP_TEXT } from "./transcriptEdits.ts";

const now = Date.now();
const today = new Date(now);
today.setHours(10, 20, 0, 0);
const epoch = (ms = Date.now()) => Math.floor(ms / 1000);
const primaryId = "preview-product-sync";
const recordingId = "preview-recording";
const progressId = "preview-progress";
const failedId = "preview-failed";
const queuedId = "preview-queued";
const importedId = "preview-imported";
const view = new URLSearchParams(globalThis.location?.search).get("view") ?? "ready";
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
  template: "general",
  summary: "The team agreed to pilot the revised onboarding flow with three research teams. The invite API contract will be locked on Friday. The pilot keeps the seven-day invite expiry and adds a resend action to the member list.",
  decisions: [
    "Limit the first pilot to the three teams already in the research group.",
    "Keep the seven-day invite expiry and add a resend action to the member list.",
  ],
  decision_sources: [[3], [6, 7]],
  action_items: [
    { task: "Update the migration checklist and test it before handoff.", assignee: "Rafi Pratama", due: null, sources: [8] },
    { task: "Review the onboarding copy and draft the pilot invite.", assignee: "Maya Chen", due: null, sources: [9, 25] },
    { task: "Bring the invite dashboard draft to review.", assignee: "Bagas Putra", due: "Thursday", sources: [11] },
  ],
  topics: [
    { title: "Pilot scope", points: ["Three research teams", "Support escalation owned by Dina"], sources: [3, 34] },
    { title: "Invite analytics", points: ["Track sent, accepted, and expired invites", "Exclude internal test accounts"], sources: [4, 11] },
  ],
};

const previewTemplates = {
  standup: {
    summary: "The invite flow is ready for internal review, and the team will freeze the API contract on Friday. Cross-workspace invites and event definitions still need checking before the pilot.",
    action_items: [
      ...sampleNotes.action_items,
      { task: "Check what happens when an admin invites someone from another workspace.", assignee: null, due: null, sources: [1] },
    ],
    topics: [
      { title: "Progress / Done", points: ["Rafi has the invite flow ready for internal review."], sources: [1] },
      { title: "Planned / Next", points: ["Bagas will bring the dashboard draft on Thursday. Rafi will review the API contract on Friday."], sources: [11, 31] },
      { title: "Blockers", points: ["Rafi flagged cross-workspace invites. Bagas flagged event definitions that still rely on email status."], sources: [1, 4] },
    ],
  },
  one_on_one: {
    summary: "Rafi has the invite flow ready for review and asked Maya to check the migration before handoff. The team discussed how he can close the cross-workspace gap and get better coverage of delivery delays.",
    topics: [
      { title: "Wins & Progress", points: ["Rafi completed the invite flow for internal review."], sources: [1] },
      { title: "Feedback & Discussion", points: ["Rafi flagged that local tests miss delays from real mail providers."], sources: [19] },
      { title: "Growth & Support", points: ["Rafi asked Maya for a second pass on the migration checklist."], sources: [8] },
      { title: "Follow-ups", points: ["Rafi will post the checklist before Friday's contract review."], sources: [31] },
    ],
  },
  client_discovery: {
    summary: "Pilot participants need clearer ways to return to their team and resend expired invites. The first rollout is limited to three research teams while the team checks adoption and support needs.",
    topics: [
      { title: "Client Goals & Pain Points", points: ["Participants struggled to return to the team list after closing the panel."], sources: [2] },
      { title: "Requirements & Constraints", points: ["Keep the seven-day expiry and allow resending from the member list."], sources: [6, 7] },
      { title: "Timeline & Stakeholders", points: ["Three research teams join the pilot. Dina owns the first after-hours escalation."], sources: [3, 34] },
      { title: "Objections / Open Questions", points: ["Can support see the invite timestamp and last sender through its existing role?"], sources: [12, 13] },
    ],
  },
  tech_review: {
    summary: "The review covered cross-workspace invites, delivery latency and the data needed by support. The pilot keeps the existing expiry policy and rolls back the new controls with a feature flag.",
    decisions: ["Keep the seven-day invite expiry and add resend to the member list.", "Defer export changes until the next round."],
    decision_sources: [[6, 7], [16]],
    topics: [
      { title: "Problem & Context", points: ["Cross-workspace invites need coverage before the contract is frozen."], sources: [1, 5] },
      { title: "Options Considered & Trade-offs", points: ["Reuse the member list for support if the current role can see the timestamp and last sender."], sources: [12, 13] },
      { title: "Risks & Edge Cases", points: ["Resends could duplicate events. Local tests miss mail-provider delays."], sources: [19, 23] },
      { title: "Architecture / Implementation Details", points: ["Turning off the flag hides the new actions and preserves pending invites."], sources: [27, 28] },
    ],
  },
  executive_brief: {
    summary: "The onboarding pilot will start with three research teams and expand once invite metrics stabilize. Friday's handoff depends on the invite contract review, and Dina owns the first support escalation.",
    decisions: sampleNotes.decisions.slice(0, 1),
    decision_sources: sampleNotes.decision_sources.slice(0, 1),
    action_items: [{ task: "Own the first after-hours pilot escalation.", assignee: "Dina Wijaya", due: null, sources: [33, 34] }],
    topics: [
      { title: "Pilot scope", points: ["Start with three teams and review invite metrics before expanding."], sources: [3] },
      { title: "Friday handoff", points: ["Review the invite contract and flag any schedule risk."], sources: [20, 31] },
      { title: "Escalation owner", points: ["Dina takes the first escalation and brings in Rafi for permissions issues."], sources: [34] },
    ],
  },
} satisfies Record<Exclude<NoteTemplate, "general">, Partial<Notes>>;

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
let stopAsk: (() => void) | null = null;
const meetings = new Map<string, MeetingDetail>();
const audioUrls = new Map<number, string>();
let missing = view === "setup";
let setupTimer: ReturnType<typeof setInterval> | undefined;

const REDACT_PII_KEY = "preview:redact-pii-for-cloud";
const REDACTION_TERMS_KEY = "preview:redaction-terms";

function savedPrivacyPreferences() {
  try {
    return {
      redact_pii_for_cloud: globalThis.sessionStorage?.getItem(REDACT_PII_KEY) === "true",
      redaction_terms: cleanRedactionTerms([globalThis.sessionStorage?.getItem(REDACTION_TERMS_KEY) ?? ""]),
    };
  } catch {
    return { redact_pii_for_cloud: false, redaction_terms: [] };
  }
}

const previewEnvStatus: EnvProviderStatus = {
  openai_key: true,
  openrouter_key: false,
  custom_key: false,
  custom_base_url: null,
};

function settingsDefaults(): Settings {
  return {
    retention: "days30", retention_notice_answered: view !== "retention", asr_lang: "en",
    mic_device: null, system_device: null, local_live_draft: true, automatic_notes: true,
    asr_provider: "auto", asr_model: null, notes_provider: "auto", notes_model: null,
    custom_base_url: null, openai_api_key: null, openrouter_api_key: null, custom_api_key: null,
    ...savedPrivacyPreferences(),
  };
}

let settings = settingsDefaults();

function hostFromUrl(raw: string): string {
  try {
    return new URL(raw).host || raw;
  } catch {
    return raw;
  }
}

function effectiveCustomBaseUrl(): string | null {
  return normalizeOptionalText(settings.custom_base_url) ?? previewEnvStatus.custom_base_url;
}

function hasOpenAiKey(): boolean {
  return normalizeOptionalText(settings.openai_api_key) !== null || previewEnvStatus.openai_key;
}

function hasOpenRouterKey(): boolean {
  return normalizeOptionalText(settings.openrouter_api_key) !== null || previewEnvStatus.openrouter_key;
}

function resolveProcessingInfo(): ProcessingInfo {
  const customUrl = effectiveCustomBaseUrl();
  switch (settings.asr_provider) {
    case "local":
      return { provider: "Local" };
    case "openai":
      return { provider: "OpenAI" };
    case "openrouter":
      return { provider: "OpenRouter" };
    case "custom":
      return { provider: "Self-hosted", host: customUrl ? hostFromUrl(customUrl) : "custom server" };
    case "auto":
      if (customUrl) return { provider: "Self-hosted", host: hostFromUrl(customUrl) };
      if (hasOpenAiKey()) return { provider: "OpenAI" };
      if (hasOpenRouterKey()) return { provider: "OpenRouter" };
      return { provider: "Local" };
  }
}

function resolveNotesDestination(): string | null {
  const customUrl = effectiveCustomBaseUrl();
  switch (settings.notes_provider) {
    case "openai":
      return hasOpenAiKey() ? "OpenAI" : null;
    case "openrouter":
      return hasOpenRouterKey() ? "OpenRouter" : null;
    case "custom":
      return customUrl ? hostFromUrl(customUrl) : null;
    case "auto":
      if (settings.asr_provider === "openai" && hasOpenAiKey()) return "OpenAI";
      if (settings.asr_provider === "openrouter" && hasOpenRouterKey()) return "OpenRouter";
      if (settings.asr_provider === "custom" && customUrl) return hostFromUrl(customUrl);
      if (customUrl) return hostFromUrl(customUrl);
      if (hasOpenAiKey()) return "OpenAI";
      if (hasOpenRouterKey()) return "OpenRouter";
      return null;
  }
}

function storedNotes(notes: Notes, edited: boolean, redacted_items = 0, focus: string | null = null): StoredNotes {
  return { notes: structuredClone(notes), created_at: epoch(), model: "Preview", edited, outdated: false, redacted_items, focus };
}

function outdatedNotes(stored: StoredNotes): StoredNotes {
  const { notes } = stored;
  return {
    ...stored, outdated: true,
    notes: {
      ...notes,
      decision_sources: notes.decisions.map(() => []),
      action_items: notes.action_items.map((item) => ({ ...item, sources: [] })),
      topics: notes.topics.map((topic) => ({ ...topic, sources: [] })),
    },
  };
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

function detail(id: string, title: string, status: Meta["status"], created_at: number, duration_s: number, online: boolean, tags: string[] = []): MeetingDetail {
  const speakers = status === "ready" ? structuredClone(namedSpeakers) : [];
  const segments = status === "ready" ? makeSegments(duration_s) : [];
  const speaker_names = Object.fromEntries(speakers.map(({ label, name }) => [label, name]));
  return {
    meta: {
      version: 1, id, title, tags, created_at, duration_s, status, online, source: "recorded",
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
    notes_busy: false, annotations: EMPTY_ANNOTATIONS, audio_deletion_at: null,
  };
}

function put(meeting: MeetingDetail) {
  meetings.set(meeting.meta.id, meeting);
  updates.emit(structuredClone(meeting.meta));
  return structuredClone(meeting.meta);
}

function importedTranscript(id: string, originalName: string) {
  const meeting = detail(id, originalName.replace(/\.[^.]+$/, ""), "ready", epoch(), 1960, false);
  const transcript = meeting.transcript;
  if (!transcript) throw new Error(S.transcriptUnavailable);
  transcript.segments = transcript.segments.slice(0, 4);
  const duration_s = Math.max(...transcript.segments.map(({ end }) => end));
  transcript.audio = { inputs: [], duration_s };
  meeting.speakers = meeting.speakers.filter(({ label }) => transcript.segments.some(({ speaker }) => speaker === label));
  meeting.meta = {
    ...meeting.meta, duration_s, source: "imported", original_name: originalName,
    audio_file: "", can_transcribe: false, consent_confirmed_at: null,
    speaker_names: Object.fromEntries(meeting.speakers.map(({ label, name }) => [label, name])),
    speaker_strip: strips(transcript.segments, duration_s, meeting.speakers),
  };
  meeting.notes = storedNotes({
    lang: "en", template: "general", summary: "The team reviewed the onboarding pilot.",
    decisions: ["Review the invite flow internally."], decision_sources: [[1]],
    action_items: [], topics: [],
  }, false);
  return meeting;
}

function withPreviewAudio(meeting: MeetingDetail) {
  const { audio_file, audio_deleted_at, duration_s } = meeting.meta;
  return structuredClone({ ...meeting, audio_path: audio_file && audio_deleted_at === null ? waveUrl(duration_s) : "" });
}

function get(id: string) {
  const meeting = meetings.get(id);
  if (!meeting) throw new Error("This meeting is no longer available.");
  return meeting;
}

function listPreviewActionItems() {
  const items: InboxActionItem[] = [];
  const newest = [...meetings.values()].sort((a, b) => b.meta.created_at - a.meta.created_at);
  for (const { meta, notes, transcript, annotations } of newest) {
    if (!notes || notes.outdated) continue;
    const segments = transcript?.segments ?? [];
    for (const { item, key } of keyedActions(notes.notes.action_items)) {
      const index = item.sources.find((index) => segments[index]);
      items.push({
        meeting_id: meta.id, meeting_title: meta.title, created_at: meta.created_at,
        action_key: key, task: item.task, assignee: item.assignee, due: item.due,
        completed: annotations.completedActions.includes(key),
        segment_index: index ?? null, timestamp_s: index === undefined ? null : segments[index].start,
      });
    }
  }
  return items.sort((a, b) => Number(a.completed) - Number(b.completed));
}

if (view !== "empty") {
  const primary = detail(primaryId, "Product sync · Onboarding pilot", "ready", epoch(today.getTime()), 1960, true, ["standup", "product"]);
  const introduction = primary.transcript?.segments[2];
  if (introduction) {
    introduction.text = `Halo, saya Maya Chen dari tim riset. ${introduction.text}`;
    const speaker = primary.speakers.find(({ label }) => label === introduction.speaker);
    if (speaker) primary.meta.speaker_names[speaker.label] = speaker.name = "Speaker 3";
  }
  put(primary);
  put(detail(progressId, "Design review · Invite flow", "transcribing", epoch(today.getTime() - 4500_000), 1380, true));
  const support = detail("preview-support", "Support handoff", "ready", epoch(now - 86_400_000), 1260, true, ["client", "support"]);
  const escalations = support.transcript?.segments[13];
  if (escalations) escalations.text = "Route billing escalations through the regional support desk.";
  const supportActions = [
    { task: "Confirm the regional escalation schedule.", assignee: "Saya", due: "Friday", sources: [13] },
    { task: "Collect test-account roles for support screenshots.", assignee: null, due: null, sources: [18] },
    { task: "Add pending invitations to the support guide.", assignee: "Maya Chen", due: "Monday", sources: [17] },
  ];
  support.notes = storedNotes({ ...sampleNotes, action_items: supportActions }, false);
  support.annotations = setScratchpad(
    toggleActionCompleted(EMPTY_ANNOTATIONS, keyedActions(supportActions)[2].key),
    "Verify the Jakarta escalation rota before handoff.",
  );
  put(support);
  put(detail(failedId, "Interview · Workspace admins", "failed", epoch(now - 172_800_000), 960, false));
  const research = detail("preview-research", "Research playback", "ready", epoch(now - 345_600_000), 1740, false, ["product", "research"]);
  research.notes = storedNotes({
    ...sampleNotes, action_items: [
      { task: "Get pilot feedback on small screens.", assignee: "Maya Chen", due: "Tuesday", sources: [21] },
    ],
  }, false);
  put(research);
  put(detail("preview-recovered", "Ops stand-up", "recovered", epoch(now - 432_000_000), 460, false));
  if (view === "queued") put(detail(queuedId, "Engineering handoff", "queued", epoch(now), 640, true));
  if (view === "outdated") {
    const meeting = get(primaryId);
    if (meeting.notes) meeting.notes = outdatedNotes(meeting.notes);
  }
  if (view === "no-notes") get(primaryId).notes = null;
  if (view === "clip-retry") {
    const segment = get(primaryId).transcript?.segments[1];
    if (segment) Object.assign(segment, { text: FAILED_CLIP_TEXT, failed: true });
  }

  if (!globalThis.location || !hasAnnotations(readLegacyAnnotations(primaryId))) {
    let annotations = toggleSegmentBookmark(EMPTY_ANNOTATIONS, 3, sampleSegments[3].start);
    annotations = toggleSegmentBookmark(annotations, 5, sampleSegments[5].start, "decision");
    annotations = setSegmentBookmarkNote(annotations, 5, "Confirm Friday API freeze with Rafi");
    annotations = toggleSegmentBookmark(annotations, 8, sampleSegments[8].start, "action");
    annotations = addLiveMarker(annotations, 195, "decision", "Lock invite API contract");
    annotations = addLiveMarker(annotations, 476, "question", "Support access for expired invites");
    get(primaryId).annotations = toggleActionCompleted(annotations, keyedActions(sampleNotes.action_items)[2].key);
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
        const { meta, notes, annotations } = get(id);
        const ready = detail(id, meta.title, "ready", meta.created_at, meta.duration_s, meta.online);
        put({ ...ready, meta: { ...ready.meta, source: meta.source, original_name: meta.original_name,
          num_speakers: meta.num_speakers }, annotations, notes: notes && outdatedNotes(notes) });
      }
    }
  }, 680));
  return next;
}

let activeRecording: { id: string; clock: RecordingClock } | null = null;
let recordingTimer: ReturnType<typeof setInterval> | undefined;

function simulateRecording(id: string, clock: RecordingClock, online: boolean) {
  activeRecording = { id, clock };
  clearInterval(recordingTimer);
  let sample = 0;
  recordingTimer = setInterval(() => {
    const active = activeRecording;
    if (!active || active.clock.kind === "paused") return;
    sample += 1;
    const pulsing = sample % 45;
    levels.emit({ track: "mic", rms: pulsing < 23 ? 0.06 + 0.09 * Math.abs(Math.sin(sample / 3)) : 0.003 });
    if (online) levels.emit({ track: "system", rms: pulsing > 18 ? 0.052 + 0.075 * Math.abs(Math.cos(sample / 4)) : 0.002 });
    if (sample % 24 === 2) {
      const elapsed = activeElapsed(active.clock);
      const index = Math.floor(sample / 24) % lines.length;
      drafts.emit({ track: online && index % 3 !== 0 ? "system" : "mic", start: Math.max(0, elapsed - 3), end: elapsed, text: lines[index][3] });
    }
  }, 220);
}

function setRecordingPause(paused: boolean): RecordingPause {
  if (!activeRecording) throw new Error("No recording is running.");
  const nowMs = performance.now();
  const state = { paused, elapsed_s: activeElapsed(activeRecording.clock, nowMs) };
  if (paused !== (activeRecording.clock.kind === "paused")) {
    activeRecording.clock = recordingClock(state, nowMs);
  }
  return state;
}

const previewStarted = now - 252_000;
const previewClock = recordingClock({ paused: false, elapsed_s: 252 });
if (view === "recording") {
  put(detail(recordingId, "Design sync · Pilot handoff", "recording", epoch(previewStarted), 0, true, ["standup", "product"]));
  simulateRecording(recordingId, previewClock, true);
}

if (view === "transcript-only") put(importedTranscript(importedId, "Onboarding captions.vtt"));

const selected = view === "empty" || view === "inbox" ? null : view === "transcript-only" ? importedId :
  view === "progress" ? progressId : view === "recording" ? recordingId :
  view === "failed" ? failedId : view === "queued" ? queuedId : primaryId;

export const initialPreview = {
  selected,
  inboxOpen: view === "inbox",
  settingsOpen: view === "settings",
  recording: view === "recording" ? {
    id: recordingId, device: "Built-in Microphone", systemDevice: "System audio", live: true, clock: previewClock, speakers: null,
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

function updateTranscript(id: string, edit: (segments: Segment[], meeting: MeetingDetail) => void, publish = false) {
  const meeting = get(id);
  const segments = meeting.transcript?.segments;
  if (!segments) throw new Error("This meeting has no transcript yet.");
  edit(segments, meeting);
  meeting.speakers = Array.from(new Set(segments.map(({ speaker }) => speaker)), (label) => ({
    label, name: meeting.meta.speaker_names[label] ?? label,
  }));
  meeting.meta.speaker_strip = strips(segments, meeting.meta.duration_s, meeting.speakers);
  if (publish) put(meeting);
  return withPreviewAudio(meeting);
}

function requiredSegment(segments: Segment[], index: number): Segment {
  const segment = segments[index];
  if (!segment) throw new Error("This transcript segment is no longer available.");
  return segment;
}

function remapNotes(meeting: MeetingDetail, remap: (index: number) => number, deduplicate: boolean) {
  if (!meeting.notes) return;
  meeting.notes.outdated = true;
  const map = (sources: number[]) => {
    const mapped = sources.map(remap);
    return deduplicate ? [...new Set(mapped)].sort((a, b) => a - b) : mapped;
  };
  const notes = meeting.notes.notes;
  notes.decision_sources = notes.decision_sources.map(map);
  notes.action_items = notes.action_items.map((item) => ({ ...item, sources: map(item.sources) }));
  notes.topics = notes.topics.map((topic) => ({ ...topic, sources: map(topic.sources) }));
}

const searchPriority: Record<SearchKind, number> = {
  title: 0, speaker: 1, marker: 2, bookmark: 2, notes: 3, scratchpad: 4, transcript: 5,
};

function searchPreview(query: string, limit = 50): SearchHit[] {
  const { tokens, tags, meetingTags } = parseMeetingQuery(query);
  if ((!tags.length && !tokens.length && !meetingTags.length) || limit <= 0) return [];
  const phrase = tokens.join(" ");
  type RankedHit = { hit: SearchHit; exact: boolean };
  const rank = (a: RankedHit, b: RankedHit) => Number(b.exact) - Number(a.exact)
    || searchPriority[a.hit.kind] - searchPriority[b.hit.kind] || b.hit.created_at - a.hit.created_at;
  const hits: RankedHit[] = [];
  for (const { meta, transcript, notes, annotations } of meetings.values()) {
    if (!matchesMeetingTags(meta.tags, meetingTags)) continue;
    const segments = transcript?.segments ?? [];
    const evidence = (index: number) => {
      const segment = segments[index];
      if (!segment) return {};
      return {
        speaker: meta.speaker_names[segment.speaker] ?? segment.speaker,
        timestamp_s: segment.start,
        segment_index: index,
      };
    };
    const citation = (sources: number[]) => evidence(sources.find((index) => segments[index]) ?? -1);
    function add(kind: SearchKind, content: string, target: Partial<Pick<SearchHit, "speaker" | "timestamp_s" | "segment_index" | "tag">> = {}) {
      if (tags.some((tag) => target.tag !== tag)) return;
      const text = content.trim();
      const folded = foldSearchText(text);
      const speaker = kind === "notes" ? "" : foldSearchText(target.speaker ?? "");
      const tag = kind === "marker" || kind === "bookmark" ? target.tag ?? null : null;
      const positions = tokens.map((token) => folded.indexOf(token));
      const titleTags = kind === "title" ? meta.tags.map(foldSearchText) : [];
      if (tokens.some((token, index) => positions[index] < 0 && !speaker.includes(token) && !tag?.includes(token)
        && !titleTags.some((name) => name.includes(token)))) return;
      const found = positions.filter((index) => index >= 0);
      const first = found.length ? Math.min(...found) : 0;
      const chars = Array.from(text);
      let offset = 0;
      const start = Math.max(0, chars.findIndex((char) => (offset += char.toLowerCase().length) > first) - 36);
      const snippet = text || !tag
        ? (start ? "…" : "") + chars.slice(start, start + 144).join("").replace(/\s+/gu, " ").trim()
          + (chars.length > start + 144 ? "…" : "")
        : "#" + tag;
      hits.push({
        hit: {
          meeting_id: meta.id, meeting_title: meta.title, created_at: meta.created_at, kind, snippet,
          speaker: target.speaker ?? null, timestamp_s: target.timestamp_s ?? null,
          segment_index: target.segment_index ?? null, tag,
        },
        exact: phrase !== "" && folded === phrase,
      });
    }

    add("title", meta.title);
    if (!tokens.length && !tags.length) continue;
    for (const name of new Set(Object.values(meta.speaker_names))) add("speaker", name, { speaker: name });
    if (!tags.length) {
      const first = hits.length;
      segments.forEach(({ text }, index) => add("transcript", text, evidence(index)));
      hits.push(...hits.splice(first).sort(rank).slice(0, 5));
    }
    if (notes && !notes.outdated) {
      const { summary, decisions, decision_sources, action_items, topics } = notes.notes;
      add("notes", summary);
      decisions.forEach((text, index) => add("notes", text, { ...citation(decision_sources[index] ?? []), tag: "decision" }));
      for (const { task, assignee, due, sources } of action_items) {
        add("notes", [task, assignee, due].filter(Boolean).join(" · "), { ...citation(sources), tag: "action" });
      }
      for (const { title, points, sources } of topics) add("notes", [title, ...points].join(" · "), citation(sources));
    }
    for (const line of annotations.scratchpad.split(/\r?\n/u)) add("scratchpad", line);
    for (const { label, time, tag } of annotations.liveMarkers) add("marker", label, { timestamp_s: time, tag });
    for (const { note, tag, start, segmentIndex } of annotations.bookmarks) {
      const segment = segments[segmentIndex];
      add("bookmark", [note, segment?.text].filter((text) => text?.trim()).join(" · "), {
        ...evidence(segmentIndex), tag, segment_index: segmentIndex, timestamp_s: segment?.start ?? start,
      });
    }
  }
  return hits.sort(rank).slice(0, Math.min(limit, 100)).map(({ hit }) => hit);
}

function previewRedactedItems(focus: string | null = null) {
  if (!settings.redact_pii_for_cloud) return 0;
  const text = focus?.toLowerCase() ?? "";
  const values = new Set(text.match(/[\w.+-]+@[\w.-]+\.[a-z]{2,}|\+?\d(?:[ .()-]*\d){7,}/g));
  for (const term of settings.redaction_terms) {
    const value = term.trim().toLowerCase();
    if (value && text.includes(value)) values.add(value);
  }
  return 3 + values.size;
}

function previewAnswer(question: string, meetingId: string | null): QaAnswer {
  const words = (text: string) => (text.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? []).map((word) => {
    switch (word) {
      case "decisions": case "keputusan": return "decision";
      case "actions": case "tindakan": return "action";
      case "items": return "item";
      case "blocker": case "blockers": case "kendala": return "blocked";
      case "clients": case "klien": return "client";
      default: return word;
    }
  });
  const broad = /\b(summari[sz]e|recap|summary|ringkas|ringkasan)\b/iu.test(question);
  const indonesian = /\b(apa|apakah|siapa|ringkas|ringkasan|kenapa|bagaimana)\b/iu.test(question);
  const stop = new Set(words(`about across all and are can did do does for from give how in is it last made me
    meeting meetings of on or our recent recently should still summarize summarise summary recap the this to was we were what
    when where which who will with yang apa apakah bagaimana dan dari di ini itu ke rapat ringkas ringkasan siapa soal tentang untuk`));
  const terms = new Set(words(question).filter((word) => !stop.has(word)));
  const scoped = meetingId === null ? [...meetings.values()] : [get(meetingId)];
  const evidence: { citation: QaCitation; score: number; opening: boolean; date: number }[] = [];
  for (const { meta, transcript, notes, annotations } of scoped) {
    if (meetingId === null && meta.status !== "ready" && !hasAnnotations(annotations)) continue;
    const segments = transcript?.segments ?? [];
    function add(quote: string, sources: number[] = [], opening = false, timestamp?: number) {
      if (!quote.trim()) return;
      const index = sources.find((index) => segments[index] && !segments[index].failed);
      const segment = index === undefined ? undefined : segments[index];
      const speaker = segment && (meta.speaker_names[segment.speaker] ?? segment.speaker);
      const matches = new Set(words([quote, speaker, meta.title].filter(Boolean).join(" ")));
      evidence.push({
        score: [...terms].filter((term) => matches.has(term)).length,
        opening, date: meta.created_at,
        citation: {
          meeting_id: meta.id, meeting_title: meta.title, quote, speaker: speaker ?? null,
          timestamp_s: segment?.start ?? timestamp ?? null, segment_index: index ?? null,
        },
      });
    }
    if (notes && !notes.outdated) {
      const { summary, decisions, decision_sources, action_items, topics } = notes.notes;
      add(summary, [], true);
      decisions.forEach((text, index) => {
        if (text.trim()) add(`Decision: ${text}`, decision_sources[index]);
      });
      for (const { item, key } of keyedActions(action_items)) {
        if (!item.task.trim()) continue;
        const completed = annotations.completedActions.includes(key);
        if (completed && /\b(open|blocked)\b/iu.test(question)) continue;
        add(`${completed ? "Completed" : "Open"} action item: ${item.task}`, item.sources);
      }
      for (const topic of topics) add([topic.title, ...topic.points].join(" · "), topic.sources);
    }
    segments.forEach((segment, index) => {
      if (!segment.failed) add(segment.text, [index], index === 0 && (!notes || notes.outdated));
    });
    for (const line of annotations.scratchpad.split(/\r?\n/u)) add(line);
    for (const marker of annotations.liveMarkers) add(marker.label || marker.tag, [], false, marker.time);
    for (const mark of annotations.bookmarks) add(mark.note || segments[mark.segmentIndex]?.text || mark.tag, [mark.segmentIndex], false, mark.start);
  }
  if (!evidence.length) throw new Error("No searchable meeting content was found.");
  const ranked = evidence.sort((a, b) => b.score - a.score || b.date - a.date);
  const matched = ranked.filter(({ score }) => score > 0);
  const selected = matched.length ? matched : broad && terms.size === 0 ? ranked.filter(({ opening }) => opening) : [];
  const citations = selected.slice(0, 3).map(({ citation }) => citation);
  const insufficient = indonesian
    ? "Catatan dan transkrip rapat tidak memuat bukti yang cukup untuk menjawab pertanyaan ini."
    : "The meeting evidence does not answer this question.";
  return {
    answer: citations.length > 1 ? citations.map(({ quote }) => `• ${quote}`).join("\n") : citations[0]?.quote ?? insufficient,
    citations,
    model: "Preview",
    searched_meetings: new Set(evidence.map(({ citation }) => citation.meeting_id)).size,
    redacted_items: previewRedactedItems(),
  };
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
  askMeetings: async (question, meetingId, onDraft) => {
    if (!question.trim()) throw new Error("Enter a question about your meetings.");
    if (stopAsk) throw new Error("A question is already in progress.");
    const answer = previewAnswer(question, meetingId);
    const text = answer.answer;
    const cuts = [Math.floor(text.length / 3), Math.floor((text.length * 2) / 3)]
      .map((at) => text.indexOf(" ", at))
      .filter((at, index, all) => at > 0 && at < text.length - 1 && all.indexOf(at) === index);
    return new Promise((resolve, reject) => {
      const timers: ReturnType<typeof setTimeout>[] = [];
      const steps = cuts.length + 1;
      cuts.forEach((cut, index) => {
        timers.push(setTimeout(() => {
          onDraft?.(text.slice(0, cut));
        }, Math.round((350 * (index + 1)) / steps)));
      });
      timers.push(setTimeout(() => {
        stopAsk = null;
        resolve(answer);
      }, 350));
      stopAsk = () => {
        for (const timer of timers) clearTimeout(timer);
        stopAsk = null;
        reject(new Error("cancelled"));
      };
    });
  },
  cancelAsk: async () => stopAsk?.(),
  notesDestination: async () => resolveNotesDestination(),
  processingInfo: async () => resolveProcessingInfo(),
  envProviderStatus: async () => structuredClone(previewEnvStatus),
  listMeetings: async () => ({
    meetings: Array.from(meetings.values(), ({ meta }) => structuredClone(meta)),
    annotation_counts: Object.fromEntries(Array.from(meetings.values()).filter(({ annotations }) => hasAnnotations(annotations)).map(({ meta, annotations }) =>
      [meta.id, annotationCount(annotations)])),
  }),
  searchMeetings: async (query, limit) => searchPreview(query, limit),
  listActionItems: async () => listPreviewActionItems(),
  toggleMeetingAction: async (id, actionKey) => {
    const meeting = get(id);
    meeting.annotations = toggleActionCompleted(meeting.annotations, actionKey);
    return structuredClone(meeting.annotations);
  },
  getMeeting: async (id) => withPreviewAudio(get(id)),
  getAnnotations: async (id) => structuredClone(get(id).annotations),
  meetingStrips: async () => Object.fromEntries(Array.from(meetings.values()).flatMap(({ meta }) => meta.speaker_strip ? [[meta.id, meta.speaker_strip]] : [])),
  startRecording: async (title, mode, consentConfirmed) => {
    if (!consentConfirmed || activeRecording) throw new Error("Recording requires participant consent and an available recorder.");
    const id = crypto.randomUUID();
    const startedAt = Date.now();
    const online = mode === "online";
    const meta = put(detail(id, title, "recording", epoch(startedAt), 0, online));
    simulateRecording(id, recordingClock({ paused: false, elapsed_s: 0 }), online);
    return { meta, device: "Built-in Microphone", system_device: online ? "System audio" : null, live: settings.local_live_draft, elapsed_s: 0 };
  },
  pauseRecording: async () => setRecordingPause(true),
  resumeRecording: async () => setRecordingPause(false),
  setMiniHud: async (enabled) => {
    if (enabled && !activeRecording) throw new Error("No recording is running.");
    return enabled;
  },
  stopRecording: async (numSpeakers) => {
    if (!activeRecording) return null;
    const { id, clock } = activeRecording;
    activeRecording = null;
    clearInterval(recordingTimer);
    const meeting = get(id);
    return queueTranscription({ ...meeting, meta: { ...meeting.meta, duration_s: activeElapsed(clock), num_speakers: numSpeakers } });
  },
  importAudio: async (path) => {
    const meeting = detail(crypto.randomUUID(), path.replace(/\.[^.]+$/, ""), "transcribing", epoch(), 640, false);
    meeting.meta.source = "imported";
    meeting.meta.original_name = path;
    return queueTranscription(meeting);
  },
  importTranscript: async (path) => {
    if (!/\.(vtt|srt)$/i.test(path)) throw new Error("Choose a WebVTT (.vtt) or SubRip (.srt) file.");
    return put(importedTranscript(crypto.randomUUID(), path));
  },
  transcribe: async (id, numSpeakers) => {
    const meeting = get(id);
    if (!meeting.meta.audio_file) throw new Error(S.noImportedAudio);
    if (meeting.meta.audio_deleted_at !== null) throw new Error("The meeting audio was deleted.");
    if (!meeting.meta.can_transcribe) throw new Error("This meeting cannot be transcribed right now.");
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
  setMeetingTags: async (id, tags) => {
    const meeting = get(id);
    return put({ ...meeting, meta: { ...meeting.meta, tags: normalizeTags(tags) } });
  },
  renameSpeaker: async (id, label, name) => {
    const meeting = get(id);
    meeting.speakers = meeting.speakers.map((speaker) => speaker.label === label ? { ...speaker, name } : speaker);
    meeting.meta.speaker_names[label] = name;
    put(meeting);
    return withPreviewAudio(meeting);
  },
  moveSegment: async (id, index, label) => updateTranscript(id, (segments, meeting) => {
    const segment = requiredSegment(segments, index);
    const count = Object.keys(meeting.meta.speaker_names).length;
    segment.speaker = label ?? `SPEAKER_${count}`;
    if (!label) meeting.meta.speaker_names[segment.speaker] = `Speaker ${count + 1}`;
  }),
  editSegmentText: async (id, index, text, restoreFailed = false) => updateTranscript(id, (segments, meeting) => {
    segments[index] = { ...requiredSegment(segments, index), text: text.trim(), failed: restoreFailed };
    if (meeting.notes) meeting.notes.outdated = true;
  }),
  splitSegment: async (id, index, splitAt) => updateTranscript(id, (segments, meeting) => {
    const segment = requiredSegment(segments, index);
    if (!Number.isInteger(splitAt) || splitAt <= 0) throw new Error("Place the cursor inside the segment text.");
    const chars = [...segment.text];
    const left = chars.slice(0, splitAt).join("").trim();
    const right = chars.slice(splitAt).join("").trim();
    if (!left || !right) throw new Error("Both segments need text.");
    const end = Math.max(segment.start, segment.end);
    const boundary = segment.start + (end - segment.start) * [...left].length / ([...left].length + [...right].length);
    segments.splice(index, 1, { ...segment, text: left, end: boundary }, { ...segment, text: right, start: boundary, end });
    const remap = (i: number) => i > index ? i + 1 : i;
    meeting.annotations = { ...meeting.annotations, bookmarks: meeting.annotations.bookmarks.map((bookmark) =>
      ({ ...bookmark, segmentIndex: remap(bookmark.segmentIndex) })) };
    remapNotes(meeting, remap, false);
  }, true),
  mergeSegment: async (id, index) => updateTranscript(id, (segments, meeting) => {
    const first = requiredSegment(segments, index);
    const next = requiredSegment(segments, index + 1);
    const failed = Boolean(first.failed && next.failed);
    const text = failed ? FAILED_CLIP_TEXT : [first, next].filter((segment) => !segment.failed)
      .map((segment) => segment.text.trim()).filter(Boolean).join(" ");
    segments.splice(index, 2, { ...first, text, failed, end: Math.max(first.end, next.end) });
    const remap = (i: number) => i > index ? i - 1 : i;
    const bookmarks = meeting.annotations.bookmarks;
    const kept = bookmarks.find((bookmark) => bookmark.segmentIndex === index);
    const removed = bookmarks.find((bookmark) => bookmark.segmentIndex === index + 1);
    meeting.annotations = { ...meeting.annotations, bookmarks: bookmarks.flatMap((bookmark) => {
      if (bookmark === kept && removed?.note.trim() && kept.note.trim() !== removed.note.trim()) {
        return [{ ...kept, note: [kept.note.trim(), removed.note.trim()].filter(Boolean).join("\n") }];
      }
      if (bookmark === removed) return kept ? [] : [{ ...bookmark, segmentIndex: index, start: first.start }];
      return [{ ...bookmark, segmentIndex: remap(bookmark.segmentIndex) }];
    }) };
    remapNotes(meeting, remap, true);
  }, true),
  retrySegment: async (id, index, hint) => {
    const { meta } = get(id);
    if (!meta.audio_file) throw new Error(S.noImportedAudio);
    if (!meta.can_transcribe) throw new Error("The meeting audio was deleted.");
    if (["recording", "queued", "transcribing"].includes(meta.status)) throw new Error("The meeting audio is in use.");
    const terms = (hint ?? "").split(/[,\n]/).map((term) => term.trim()).filter(Boolean);
    await new Promise((resolve) => setTimeout(resolve, 400));
    return updateTranscript(id, (segments, meeting) => {
      if (!meeting.meta.can_transcribe) throw new Error("The meeting audio was deleted.");
      const segment = requiredSegment(segments, index);
      const text = terms.length ? `The team discussed ${terms.join(", ")}.` : "The team continued the discussion.";
      segments[index] = { ...segment, text, failed: false };
      if (meeting.notes) meeting.notes.outdated = true;
    });
  },
  deleteMeeting: async (id) => { stopJob(id); meetings.delete(id); },
  deleteAudio: async (id) => {
    const meeting = get(id);
    if (!meeting.meta.audio_file) throw new Error(S.noImportedAudio);
    return put({ ...meeting, meta: { ...meeting.meta, audio_deleted_at: epoch(), can_transcribe: false } });
  },
  getSettings: async () => structuredClone(settings),
  saveSettings: async (next) => {
    settings = {
      ...normalizeProviderSettings(structuredClone(next)),
      redaction_terms: cleanRedactionTerms(next.redaction_terms),
    };
    try {
      globalThis.sessionStorage?.setItem(REDACT_PII_KEY, String(settings.redact_pii_for_cloud));
      globalThis.sessionStorage?.setItem(REDACTION_TERMS_KEY, settings.redaction_terms.join("\n"));
    } catch {
    }
    return structuredClone(settings);
  },
  listAudioDevices: async () => ({
    inputs: [{ name: "Built-in Microphone", is_default: true, supports_input: true }, { name: "USB Microphone", is_default: false, supports_input: true }],
    outputs: [{ name: "System audio", is_default: true, supports_input: false }, { name: "Headphones", is_default: false, supports_input: false }],
  }),
  retentionNoticeCounts: async () => ({ days7: 0, days30: 0, days90: 0, never: 0 }),
  answerRetentionNotice: async (retention) => {
    settings = { ...settings, retention, retention_notice_answered: true };
    return structuredClone(settings);
  },
  exportMeeting: async (id, format) => {
    const meeting = get(id);
    switch (format) {
      case "markdown":
      case "json":
      case "docx":
      case "html":
        if (!meeting.transcript) throw new Error(S.transcriptUnavailable);
        return;
    }
  },
  exportAudioClip: async (id, index) => {
    const { meta, transcript } = get(id);
    if (meta.status === "recording") throw new Error(S.recordingElsewhere);
    if (meta.audio_deleted_at !== null) throw new Error("This meeting's audio was deleted.");
    if (!meta.audio_file) throw new Error(S.noImportedAudio);
    if (!transcript) throw new Error(S.transcriptUnavailable);
    requiredSegment(transcript.segments, index);
  },
  exportActionItemsIcs: async (_path, meetingId) => {
    const count = listPreviewActionItems().filter(
      (item) => !item.completed && (meetingId === null || item.meeting_id === meetingId),
    ).length;
    if (count === 0) throw new Error(S.noOpenActionsToExport);
    return count;
  },
  generateNotes: (id, lang, template, focus, generation, consent) => {
    const meeting = get(id);
    const destination = resolveNotesDestination();
    if (!destination || consent !== destination || meeting.notes_busy || (generation !== "replace" && meeting.notes)) {
      return Promise.reject(new Error("Cannot start notes generation."));
    }
    const content = template === "general" ? sampleNotes : previewTemplates[template];
    const normalizedFocus = Array.from(focus?.split(/[\r\n]/).map((line) => line.trim()).filter(Boolean).join(" ") ?? "")
      .slice(0, 400).join("").trimEnd() || null;
    const summary = normalizedFocus ? `${content.summary} ${S.savedNotesFocus(normalizedFocus)}` : content.summary;
    const redactedItems = previewRedactedItems(normalizedFocus);
    meeting.notes_busy = true;
    return new Promise((resolve, reject) => {
      notesCancels.set(id, () => reject("cancelled"));
      notesJobs.set(id, setTimeout(() => {
        meeting.notes_busy = false;
        const model = normalizeOptionalText(settings.notes_model) ?? "Preview";
        meeting.notes = {
          ...storedNotes({ ...sampleNotes, ...content, summary, lang, template }, false, redactedItems, normalizedFocus),
          model,
        };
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
    meeting.notes = meeting.notes
      ? { ...meeting.notes, notes: structuredClone(notes), edited: true }
      : storedNotes(notes, true);
    return structuredClone(meeting.notes);
  },
  saveAnnotations: async (id, annotations) => {
    const meeting = get(id);
    meeting.annotations = structuredClone(annotations);
  },
  openMicSettings: async () => {},
  openSystemAudioSettings: async () => {},
  openLogsFolder: async () => {},
  pickOpenFile: (options) => openDemoAudioFile(options),
  pickSaveFile: async (options) => options?.defaultPath ?? null,
};

export function openDemoAudioFile(options?: OpenFileOptions): Promise<string | null> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = options?.filters?.flatMap(({ extensions }) => extensions.map((extension) => `.${extension}`)).join(",") ?? "audio/*";
    input.addEventListener("change", () => resolve(input.files?.item(0)?.name ?? null), { once: true });
    input.addEventListener("cancel", () => resolve(null), { once: true });
    input.click();
  });
}
