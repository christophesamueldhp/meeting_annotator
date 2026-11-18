import type { Retention, Status } from "./api";

export const S = {
  record: "Record",
  recording: "Recording",
  importFile: "Import file…",
  audioFiles: "Audio",
  meetings: "Meetings",
  noMeetings: "No meetings yet.",
  today: "Today",
  yesterday: "Yesterday",
  previousWeek: "Previous 7 days",
  empty: "Record a meeting or import an audio file to get started.",
  dismiss: "Dismiss",
  cancel: "Cancel",
  save: "Save",
  delete: "Delete",

  setupTitle: "Download speech models",
  setupBody: "Speaker separation runs on this Mac. Its models are downloaded once.",
  download: "Download",
  retry: "Retry",
  setupHint: "If the connection drops, press Retry. The download continues where it stopped.",
  done: "Done",
  waiting: "Waiting",
  megabytes: (done: string, total: string | null) => (total ? `${done} / ${total} MB` : `${done} MB`),

  speakers: "Speakers",
  auto: "Auto",
  stop: "Stop",
  stopping: "Stopping…",
  notice: "Let everyone in the meeting know it is being recorded.",
  micBlockedTitle: "Microphone access is off",
  micBlockedBody: "Allow Meeting Annotator to use the microphone in System Settings, then press Record again.",
  micSilent: "The microphone is silent. Check that it isn't muted and that Meeting Annotator may use it in System Settings. The recording continues with the meeting audio.",
  openSettings: "Open System Settings",
  recordingMode: "Recording mode",
  inPerson: "In person",
  online: "Online",
  otherParticipants: "Other participants",
  mic: "Mic",
  owner: "Saya",
  others: "Others",
  draftCaption: "Live draft. The final transcript is made after you stop.",
  draftUnavailable: "Live draft unavailable. The recording continues.",
  systemBlockedTitle: "System audio access is off",
  systemBlockedBody:
    "Allow Meeting Annotator to record system audio in System Settings, then press Record again. Or record only your microphone.",
  micOnly: "Continue with mic only",
  noSystemAudioYet:
    "No system audio yet. If others are already talking, check that Meeting Annotator may record system audio.",
  systemAudioMissing: "System audio wasn't recorded, so this meeting is transcribed from the microphone only.",

  queued: "Waiting for the previous transcription to finish.",
  stages: {
    load: "Loading models",
    decode: "Reading audio",
    vad: "Finding speech",
    diarize: "Finding speakers",
    echo: "Removing echo",
    transcribe: "Transcribing speech",
  } as Record<string, string>,
  clips: (done: number, total: number) => `${done} of ${total} clips`,
  keepWorking: "You can keep using the app or record another meeting.",
  transcriptionProgress: "Transcription progress",

  failedTitle: "Transcription failed",
  cancelledTitle: "Transcription cancelled",
  cancelledBody: "The audio is kept, so you can transcribe it again.",
  recoveredTitle: "Recording recovered",
  recoveredBody: "The app closed during this recording. The audio up to that point was saved.",
  transcriptUnreadableTitle: "Transcript can't be opened",
  recordingElsewhere: "This meeting is still recording.",
  transcribe: "Transcribe",

  exportMenu: "Export",
  exportMarkdown: "Markdown",
  exportWord: "Word",
  exportJson: "JSON",
  exported: (path: string) => `Saved ${path}`,
  audioUnavailable: "The audio of this meeting can't be played.",
  moreMenu: "More actions",
  renameMeeting: "Rename meeting",
  transcribeAgain: "Transcribe again",
  newSpeaker: "New speaker…",
  playFrom: (time: string) => `Play from ${time}`,
  failedClips: (n: number) =>
    n === 1
      ? "1 clip could not be transcribed and is marked [not transcribed]."
      : `${n} clips could not be transcribed and are marked [not transcribed].`,
  speakerFor: (time: string) => `Speaker at ${time}`,
  confirmRecordTitle: "Have you told everyone?",
  confirmRecordBody: "Everyone in the meeting must know it is being recorded before you start.",
  confirmRecordLabel: "They know, start recording",
  confirmRetranscribeTitle: "Transcribe again?",
  confirmRetranscribeBody: "Your edits to this transcript will be replaced.",
  confirmDeleteTitle: "Delete this meeting?",
  confirmDeleteBody:
    "The recording, its transcript and its notes will be removed from this Mac. Files you exported are not removed.",
  deleteAudio: "Delete audio",
  confirmDeleteAudioTitle: "Delete the audio of this meeting?",
  confirmDeleteAudioBody:
    "The transcript and notes stay. The meeting can no longer be played or transcribed again.",
  audioDeleted: (date: string) => `Audio deleted on ${date}`,
  audioDeletionIn: (days: number) =>
    days === 0
      ? "Audio will be deleted within a day"
      : days === 1
        ? "Audio will be deleted in 1 day"
        : `Audio will be deleted in ${days} days`,
  settings: "Settings",
  retentionLabel: "Keep audio for",
  retentionBody:
    "The audio of a transcribed meeting is deleted after this period, counted from the day of the meeting. Transcripts and notes stay.",
  retentions: { days7: "7 days", days30: "30 days", days90: "90 days", never: "Never" } as Record<Retention, string>,
  retentionNoticeTitle: "Audio is now deleted automatically",
  retentionNoticeBody:
    "By default, the audio of a transcribed meeting is deleted 30 days after the meeting. Choose another period below if you prefer. Transcripts and notes stay. You can change this later in Settings.",
  retentionNoticeCount: (meetings: number) =>
    meetings === 0
      ? "No meeting loses its audio now."
      : meetings === 1
        ? "1 meeting loses its audio as soon as you continue."
        : `${meetings} meetings lose their audio as soon as you continue.`,
  retentionNoticeConfirm: "Continue",
  notes: "Notes",
  notesLanguage: "Notes language",
  notesLangs: { id: "Indonesian", en: "English" },
  generateNotes: "Generate notes",
  regenerateNotes: "Regenerate",
  generatingNotes: "Generating notes…",
  waitForNotes: "Wait for the notes to finish.",
  confirmRegenerateTitle: "Regenerate notes?",
  confirmRegenerateBody: "Your edits to the notes will be replaced.",
  notesOwner: "owner",
  notesDue: "due",
  notesHeadings: {
    id: { summary: "Ringkasan", decisions: "Keputusan", actions: "Action item", topics: "Topik" },
    en: { summary: "Summary", decisions: "Decisions", actions: "Action items", topics: "Topics" },
  },
  notesEmpty: "Summary, decisions and action items from this transcript.",
  notesOutdated: "These notes are from an earlier transcript and are left out of exports until you regenerate them.",
  regenerateNotesLabel: "Regenerate notes",
  transcript: "Transcript",
  play: "Play",
  pause: "Pause",
  playbackPosition: "Playback position",
  ofTotal: (total: string) => ` of ${total}`,
  timeOf: (time: string, total: string) => `${time} of ${total}`,
  whoSpoke: "Who spoke when",
  whoIsTalking: "Who is talking",
  renameSpeaker: "Rename speaker",
  speakerCount: (n: number) => (n === 1 ? "1 speaker" : `${n} speakers`),

  pills: {
    recording: "Live",
    queued: "Queued",
    failed: "Failed",
    cancelled: "Cancelled",
    recovered: "Recovered",
  } as Partial<Record<Status, string>>,
};
