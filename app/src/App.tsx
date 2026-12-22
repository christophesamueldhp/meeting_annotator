import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  api,
  errorText,
  events,
  initialPreview,
  openAudioFile,
  type InboxActionItem,
  type JobProgress,
  type MeetingAnnotations,
  type Meta,
  type MissingModel,
  type ProcessingInfo,
  type RecordingError,
  type RecordingMode,
  type Settings,
} from "./api";
import { CommandPalette, MeetingFinder } from "./components/MeetingFinder";
import { ActionInboxPane } from "./components/ActionInboxPane";
import { AskPane, type AskTurn } from "./components/AskPane";
import { BrandMark } from "./components/BrandMark";
import { Confirm } from "./components/Confirm";
import { Icon, type IconName } from "./components/Icon";
import { MicBlocked, RecordingElsewhere, RecordingPane, SystemAudioBlocked } from "./components/RecordingPane";
import { ProgressPane } from "./components/ProgressPane";
import { RetentionNotice } from "./components/RetentionNotice";
import { BoundScratchpad } from "./components/Scratchpad";
import { SettingsDialog } from "./components/SettingsDialog";
import { SetupScreen } from "./components/SetupScreen";
import { Sidebar, type Selection } from "./components/Sidebar";
import { StatusPane } from "./components/StatusPane";
import { TagEditor } from "./components/TagEditor";
import { THEME_KEY, loadTheme, type Theme } from "./lib/theme";
import { Toast, useToast } from "./components/Toast";
import { TranscriptPane } from "./components/TranscriptPane";
import { meetingTitle } from "./format";
import { automaticNotes, generateAfterFlush } from "./lib/automaticNotes";
import { consentText } from "./lib/consent";
import { annotationCount, createAnnotationStore, EMPTY_ANNOTATIONS, pendingLegacyMarkCounts, setScratchpad } from "./lib/annotations";
import { createLatestRequest } from "./lib/latestRequest";
import { remapCompletedActions, type ActionNotesSave } from "./lib/noteItems";
import type { SearchJump } from "./lib/search";
import { choosePane } from "./lib/pane";
import { annotationLoadTarget, isProblem, reactTo, recordingStartReaction, type Reaction } from "./lib/recording";
import { activeElapsed, recordingClock, type RecordingClock } from "./lib/recordingClock";
import { createSaveQueue, notesSaves } from "./lib/saveQueue";
import { libraryTags } from "./lib/tags";
import type { Strip } from "./lib/timeline";
import { EMPTY_UNDO, type PendingTranscriptEdit, type TextUndo } from "./lib/transcriptEdits";
import { S } from "./strings";
import { useEvent } from "./useEvent";

const AUDIO_EXTENSIONS = ["wav", "mp3", "m4a", "aac", "mp4", "flac", "ogg"];
const TRANSCRIPT_EXTENSIONS = ["vtt", "srt"];
const MODE_KEY = "recording-mode";

function loadMode(): RecordingMode {
  try {
    return localStorage.getItem(MODE_KEY) === "online" ? "online" : "in-person";
  } catch {
    return "in-person";
  }
}

export default function App() {
  const [missing, setMissing] = useState<MissingModel[] | null>(null);
  const [ready, setReady] = useState(false);
  const [setupError, setSetupError, clearSetupError] = useToast();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [settingsSaves] = useState(createSaveQueue);
  const [settingsOpen, setSettingsOpen] = useState(initialPreview?.settingsOpen ?? false);
  const [theme, setTheme] = useState<Theme>(loadTheme);
  const [processing, setProcessing] = useState<ProcessingInfo | null>(null);
  const [processingError, setProcessingError] = useState<string | null>(null);
  const processingRequest = useRef(createLatestRequest());
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);
  const toggleTheme = useCallback(() => {
    setTheme((current) => {
      const next: Theme = current === "dark" ? "light" : "dark";
      try {
        localStorage.setItem(THEME_KEY, next);
      } catch {
      }
      return next;
    });
  }, []);
  const check = useCallback(() => {
    return api.setupStatus().then((models) => {
      setMissing(models);
      if (models.length === 0) setReady(true);
      clearSetupError();
    }).catch((e) => setSetupError(errorText(e)));
  }, [clearSetupError, setSetupError]);
  useEvent(events.setupDone, () => { void check(); });
  useEffect(() => {
    void check();
    settingsSaves.enqueue("preferences", async () => setSettings(await api.getSettings()))
      .catch((e) => setSetupError(errorText(e)));
    void refreshProcessing();
  }, [check, setSettings, settingsSaves, setSetupError]);

  async function refreshProcessing() {
    const isCurrent = processingRequest.current.start();
    setProcessing(null);
    setProcessingError(null);
    await api.processingInfo().then(
      (info) => { if (isCurrent()) setProcessing(info); },
      (e) => { if (isCurrent()) setProcessingError(errorText(e)); },
    );
  }

  const openSettings = useCallback(async () => {
    await settingsSaves.settled("preferences");
    if (settings === null) {
      try {
        await settingsSaves.enqueue("preferences", async () => setSettings(await api.getSettings()));
      } catch (e) {
        setSetupError(errorText(e));
        return;
      }
    }
    setSettingsOpen(true);
    void refreshProcessing();
  }, [settings, settingsSaves, setSetupError]);

  async function saveSettings(next: Settings) {
    await settingsSaves.enqueue("preferences", async () => setSettings(await api.saveSettings(next)));
    await Promise.all([refreshProcessing(), check()]);
    setSettingsOpen(false);
  }

  if (missing === null) return setupError ? <p className="empty error-text">{setupError.message}</p> : null;
  return (
    <>
      {ready ? (
        <Main settings={settings} theme={theme} onThemeToggle={toggleTheme} onSettings={openSettings}
          onSettingsChange={setSettings} />
      ) : (
        <SetupScreen missing={missing} onDone={check} onSettings={openSettings} />
      )}
      {settingsOpen && settings && (
        <SettingsDialog
          settings={settings}
          processing={processing}
          processingError={processingError}
          missingModels={ready ? missing : []}
          onModelsDownloaded={check}
          onSave={saveSettings}
          onOpenLogs={api.openLogsFolder}
          onCancel={() => setSettingsOpen(false)}
        />
      )}
      {setupError && <Toast message={setupError.message} revision={setupError.revision} onClose={clearSetupError} />}
    </>
  );
}

interface Recording {
  id: string;
  device: string;
  systemDevice: string | null;
  live: boolean;
  clock: RecordingClock;
  speakers: number | null;
}

interface RecordingConsent {
  destination: string | null;
  mode: RecordingMode;
  info: ProcessingInfo;
}

function Main({ settings, theme, onThemeToggle, onSettings, onSettingsChange }: {
  settings: Settings | null;
  theme: Theme;
  onThemeToggle: () => void;
  onSettings: () => void;
  onSettingsChange: (settings: Settings) => void;
}) {
  const [meetings, setMeetings] = useState<Meta[]>([]);
  const [selected, setSelected] = useState(initialPreview?.selected ?? null);
  const [reviewTools, setReviewTools] = useState<HTMLDivElement | null>(null);
  const [transcriptVisible, setTranscriptVisible] = useState(false);
  const [sidebarOpen, setSidebarOpen] = useState(() => window.innerWidth > 760);
  const [commandsOpen, setCommandsOpen] = useState(false);
  const [insertedNote, setInsertedNote] = useState<{ id: string; sequence: number }>();
  const [askExpanded, setAskExpanded] = useState(false);
  const [askTurns, setAskTurns] = useState<AskTurn[]>([]);
  const [workspace, setWorkspace] = useState<"meeting" | "inbox" | "ask">(initialPreview?.inboxOpen ? "inbox" : "meeting");
  const [inbox, setInbox] = useState<
    { kind: "loading" | "failed" } | { kind: "ready"; items: InboxActionItem[] }
  >({ kind: "loading" });
  const [inboxRevision, setInboxRevision] = useState(0);
  const inboxRequests = useRef(createLatestRequest());
  const [searchJump, setSearchJump] = useState<SearchJump | null>(null);
  const [recording, setRecording] = useState<Recording | null>(initialPreview?.recording ?? null);
  const activeRecording = useRef(recording);
  const starting = useRef<RecordingError[] | null>(null);
  const [startingRecording, setStartingRecording] = useState(false);
  const consentRequest = useRef(false);
  const [consent, setConsent] = useState<RecordingConsent | null>(null);
  const [stopping, setStopping] = useState(false);
  const isStopping = useRef(false);
  const [togglingPause, setTogglingPause] = useState(false);
  const isTogglingPause = useRef(false);
  const [miniHud, setMiniHud] = useState(false);
  const miniHudRef = useRef(false);
  const updateMiniHud = useCallback((enabled: boolean) => {
    miniHudRef.current = enabled;
    setMiniHud(enabled);
  }, []);
  const [changingHud, setChangingHud] = useState(false);
  const pendingHud = useRef<Promise<void> | null>(null);
  const [progress, setProgress] = useState<Record<string, JobProgress>>({});
  const [automatic] = useState(automaticNotes);
  const [generating, setGenerating] = useState<readonly string[]>([]);
  const [automaticErrors, setAutomaticErrors] = useState<Readonly<Record<string, string>>>({});
  const clearAutomaticError = useCallback((id: string) => {
    setAutomaticErrors((previous) => {
      if (!Object.hasOwn(previous, id)) return previous;
      const { [id]: _gone, ...rest } = previous;
      return rest;
    });
  }, []);
  const jobStatuses = useRef(new Map<string, Meta["status"] | null>());
  const [toast, setToast, closeToast] = useToast();
  const [micBlocked, setMicBlocked] = useState(false);
  const [micSilent, setMicSilent] = useState(false);
  const [systemBlocked, setSystemBlocked] = useState(false);
  const [mode, setMode] = useState<RecordingMode>(loadMode);
  const [legacyStrips, setLegacyStrips] = useState<Record<string, Strip>>({});
  const [annotations] = useState(() => createAnnotationStore(api.saveAnnotations));
  const actionNoteEdits = useRef(new Set<string>());
  const [undoHistory, setUndoHistory] = useState(() => new Map<string, readonly TextUndo[]>());
  const [transcriptEdits] = useState(() => new Map<string, PendingTranscriptEdit>());
  const [transcriptEditRevision, renderTranscriptEdits] = useState(0);
  const [storedMarkCounts, setStoredMarkCounts] = useState<Record<string, number>>({});
  const paneRef = useRef<HTMLElement>(null);
  const [actionRevision, renderActions] = useState(0);
  const [markRevision, renderMarks] = useState(0);

  useEffect(() => { paneRef.current?.scrollTo(0, 0); }, [selected, workspace]);
  useEffect(() => {
    const flush = () => { void annotations.flushAll().catch(() => {}); };
    window.addEventListener("pagehide", flush);
    window.addEventListener("beforeunload", flush);
    return () => {
      window.removeEventListener("pagehide", flush);
      window.removeEventListener("beforeunload", flush);
    };
  }, [annotations]);

  const annotationError = useCallback((e: unknown) => setToast(S.annotationSaveFailed(errorText(e))), [setToast]);
  const refreshInbox = useCallback(() => {
    inboxRequests.current.invalidate();
    setInboxRevision((revision) => revision + 1);
  }, []);

  const publishAnnotations = useCallback((before: MeetingAnnotations | undefined, after: MeetingAnnotations) => {
    if (before === undefined || annotationCount(before) !== annotationCount(after)) renderMarks((revision) => revision + 1);
    if (!sameActions(before ?? EMPTY_ANNOTATIONS, after)) renderActions((revision) => revision + 1);
  }, []);

  const openAnnotations = useCallback((id: string, stored: MeetingAnnotations) => {
    if (annotations.get(id)) return;
    const migration = annotations.open(id, stored);
    const data = annotations.get(id) ?? stored;
    void migration?.then(() => {
      if (!sameActions(stored, data)) refreshInbox();
    }, annotationError);
    publishAnnotations(undefined, data);
  }, [annotations, annotationError, publishAnnotations, refreshInbox]);

  const replaceAnnotations = useCallback((id: string, stored: MeetingAnnotations) => {
    const before = annotations.get(id) ?? EMPTY_ANNOTATIONS;
    annotations.replace(id, stored);
    publishAnnotations(before, stored);
    if (!sameActions(before, stored)) refreshInbox();
  }, [annotations, publishAnnotations, refreshInbox]);

  const updateUndoHistory = useCallback((id: string, update: (history: readonly TextUndo[]) => readonly TextUndo[]) => {
    setUndoHistory((previous) => {
      const next = new Map(previous);
      const history = update(previous.get(id) ?? EMPTY_UNDO);
      if (history.length) next.set(id, history);
      else next.delete(id);
      return next;
    });
  }, []);

  const setTranscriptEdit = useCallback((id: string, edit: PendingTranscriptEdit | null) => {
    if (edit === null) transcriptEdits.delete(id);
    else {
      if (transcriptEdits.has(id)) return false;
      transcriptEdits.set(id, edit);
    }
    renderTranscriptEdits((revision) => revision + 1);
    return true;
  }, [transcriptEdits]);

  const editAnnotations = useCallback((id: string, edit: (data: MeetingAnnotations) => MeetingAnnotations) => {
    const active = transcriptEdits.get(id);
    if (active && active !== "text") return;
    const before = annotations.get(id) ?? EMPTY_ANNOTATIONS;
    const save = annotations.edit(id, edit);
    const after = annotations.get(id) ?? EMPTY_ANNOTATIONS;
    publishAnnotations(before, after);
    void save?.then(() => {
      if (!sameActions(before, after)) refreshInbox();
    }, annotationError);
  }, [annotations, annotationError, publishAnnotations, refreshInbox]);

  const actionToggleDisabled = useCallback((id: string, key: string) => {
    const active = transcriptEdits.get(id);
    return actionNoteEdits.current.has(id) || (active !== undefined && active !== "text") || annotations.isActionPending(id, key);
  }, [annotations, transcriptEdits]);

  const saveActionNotes = useCallback((id: string, save: ActionNotesSave) => {
    actionNoteEdits.current.add(id);
    renderActions((revision) => revision + 1);
    return notesSaves.enqueue(id, async () => {
      await annotations.flush(id);
      const stored = await api.saveNotes(id, save.notes);
      const before = annotations.get(id) ?? EMPTY_ANNOTATIONS;
      const write = annotations.edit(id, (data) => {
        const completedActions = remapCompletedActions({
          previousActions: save.previousActions, nextActions: stored.notes.action_items,
          change: save.change, completedActions: data.completedActions,
        });
        return completedActions === data.completedActions ? data : { ...data, completedActions };
      });
      const after = annotations.get(id) ?? EMPTY_ANNOTATIONS;
      if (before !== after) publishAnnotations(before, after);
      setInbox((current) => current.kind === "ready"
        ? { kind: "ready", items: current.items.filter((item) => item.meeting_id !== id) } : current);
      save.onSaved(stored);
      if (write) await write.then(refreshInbox, annotationError);
    }).finally(() => {
      actionNoteEdits.current.delete(id);
      renderActions((revision) => revision + 1);
    });
  }, [annotations, annotationError, publishAnnotations, refreshInbox]);

  const toggleAction = useCallback((id: string, key: string) => {
    if (actionToggleDisabled(id, key)) return;
    const save = annotations.toggleAction({
      id, key,
      load: () => api.getAnnotations(id),
      toggle: () => api.toggleMeetingAction(id, key),
    });
    if (!save) return;
    renderActions((revision) => revision + 1);
    void save.then(refreshInbox, annotationError).finally(() => {
      renderActions((revision) => revision + 1);
    });
  }, [actionToggleDisabled, annotations, annotationError, refreshInbox]);

  const openMeeting = useCallback((id: string, hit?: SearchJump["hit"]) => {
    setAskExpanded(false);
    setWorkspace("meeting");
    setSelected(id);
    setSearchJump((previous) => hit ? { hit, sequence: (previous?.sequence ?? 0) + 1 } : null);
  }, []);

  const changeMode = useCallback((next: RecordingMode) => {
    setMode(next);
    try {
      localStorage.setItem(MODE_KEY, next);
    } catch {
    }
  }, []);
  function show({ blocked, toast }: Reaction) {
    if (blocked === "mic") setMicBlocked(true);
    if (blocked === "system") setSystemBlocked(true);
    if (toast !== null) setToast(toast);
  }
  const fail = useCallback((e: unknown) => setToast(errorText(e)), [setToast]);
  const changeTags = useCallback(async (id: string, tags: string[]) => {
    try {
      const updated = await api.setMeetingTags(id, tags);
      setMeetings((list) => list.map((meeting) => meeting.id === id ? { ...meeting, tags: updated.tags } : meeting));
    } catch (error) {
      fail(error);
    }
  }, [fail]);
  useEffect(() => {
    const request = inboxRequests.current;
    const isCurrent = request.start();
    const timer = setTimeout(() => {
      void api.listActionItems().then(
        (items) => { if (isCurrent()) setInbox({ kind: "ready", items }); },
        () => { if (isCurrent()) setInbox({ kind: "failed" }); },
      );
    }, 80);
    return () => {
      request.invalidate();
      clearTimeout(timer);
    };
  }, [inboxRevision]);
  useEvent(events.notesDone, refreshInbox);
  useEffect(() => {
    let active = true;
    api.listMeetings().then(async ({ meetings: list, annotation_counts }) => {
      if (!active) return;
      setStoredMarkCounts({ ...pendingLegacyMarkCounts(), ...annotation_counts });
      for (const { id, status } of list) {
        if (jobStatuses.current.has(id)) continue;
        jobStatuses.current.set(id, status);
        if (status !== "queued" && status !== "transcribing") clearProgress(id);
      }
      setMeetings((previous) => {
        const updated = new Set(previous.map((m) => m.id));
        return [...previous, ...list.filter((m) => !updated.has(m.id) && jobStatuses.current.get(m.id) !== null)].sort(newestFirst);
      });
      if (list.some((m) => m.status === "ready" && m.speaker_strip === null)) {
        const strips = await api.meetingStrips();
        if (active) setLegacyStrips(strips);
      }
    }).catch((e) => {
      if (active) fail(e);
    });
    return () => { active = false; };
  }, []);
  useEvent(events.meetingUpdated, (meta) => {
    if (jobStatuses.current.get(meta.id) === null) return;
    setMeetings((list) => upsert(list, meta));
    const status = jobStatuses.current.get(meta.id);
    jobStatuses.current.set(meta.id, meta.status);
    const request = automatic.take(meta, settings);
    if (request) {
      clearAutomaticError(meta.id);
      setGenerating((ids) => [...ids, meta.id]);
      void generateAfterFlush(request, notesSaves, annotations, api.generateNotes)
        .then(() => {
          clearAutomaticError(meta.id);
          setToast(`Unified Notes ready for ${meta.title}.`);
        }, (error) => {
          const message = errorText(error);
          if (message !== "cancelled") {
            setAutomaticErrors((previous) => ({ ...previous, [meta.id]: message }));
          }
          setToast(`Unified Notes for ${meta.title}: ${message}`);
        })
        .finally(() => setGenerating((ids) => ids.filter((id) => id !== meta.id)));
    }
    const previous = meetings.find((meeting) => meeting.id === meta.id);
    if ((status !== meta.status && (status === "ready" || meta.status === "ready")) ||
      (previous && status === "ready" && previous.title !== meta.title)) refreshInbox();
    if (meta.status !== "transcribing") clearProgress(meta.id);
  });
  useEvent(events.jobProgress, (p) => {
    const status = jobStatuses.current.get(p.id);
    if (status !== undefined && status !== "queued" && status !== "transcribing") return;
    setProgress((all) => ({ ...all, [p.id]: p }));
  });

  function clearProgress(id: string) {
    setProgress((all) => {
      if (!Object.hasOwn(all, id)) return all;
      const { [id]: _stale, ...rest } = all;
      return rest;
    });
  }
  useEvent(events.recordingError, (event) => {
    if (starting.current) {
      starting.current.push(event);
    } else if (event.id === activeRecording.current?.id) {
      if (event.problem.kind === "mic_silent") setMicSilent(true);
      handleRecordingReaction(reactTo(event.problem));
    }
  });

  function handleRecordingReaction(reaction: Reaction) {
    show(reaction);
    if (reaction.stop) void stopRecording(activeRecording.current?.speakers ?? null, "problem");
  }

  function updateRecording(next: Recording | null) {
    activeRecording.current = next;
    setRecording(next);
  }

  const requestConsent = useCallback(async (recordMode: RecordingMode) => {
    if (consentRequest.current || consent || starting.current || activeRecording.current || isStopping.current) return;
    consentRequest.current = true;
    try {
      const info = await api.processingInfo();
      const destination = settings?.automatic_notes ? await api.notesDestination() : null;
      setConsent({ mode: recordMode, info, destination });
    } catch (e) {
      fail(e);
    } finally {
      consentRequest.current = false;
    }
  }, [consent, fail, settings?.automatic_notes]);

  async function startRecording(confirmed: RecordingConsent) {
    if (starting.current || activeRecording.current || isStopping.current) return;
    const earlyErrors: RecordingError[] = [];
    starting.current = earlyErrors;
    setStartingRecording(true);
    setConsent(null);
    setMicBlocked(false);
    setMicSilent(false);
    setSystemBlocked(false);
    try {
      const started = await api.startRecording(meetingTitle(new Date()), confirmed.mode, true);
      automatic.record(started.meta.id, confirmed.destination);
      openAnnotations(started.meta.id, EMPTY_ANNOTATIONS);
      setMeetings((list) => list.some((m) => m.id === started.meta.id) ? list : upsert(list, started.meta));
      updateRecording({
        id: started.meta.id,
        device: started.device,
        systemDevice: started.system_device,
        live: started.live,
        clock: recordingClock({ paused: false, elapsed_s: started.elapsed_s }),
        speakers: null,
      });
      openMeeting(started.meta.id);
      if (earlyErrors.some((error) => error.id === started.meta.id && error.problem.kind === "mic_silent")) {
        setMicSilent(true);
      }
      const reaction = recordingStartReaction(started.meta.id, earlyErrors);
      if (reaction) handleRecordingReaction(reaction);
    } catch (e) {
      show(reactTo(isProblem(e) ? e : { kind: "other", message: errorText(e) }));
    } finally {
      starting.current = null;
      setStartingRecording(false);
    }
  }

  async function toggleRecordingPause() {
    const active = activeRecording.current;
    if (!active || isStopping.current || isTogglingPause.current) return;
    isTogglingPause.current = true;
    setTogglingPause(true);
    const pausing = active.clock.kind === "running";
    if (pausing) {
      updateRecording({ ...active, clock: recordingClock({ paused: true, elapsed_s: activeElapsed(active.clock) }) });
    }
    try {
      const result = await (pausing ? api.pauseRecording() : api.resumeRecording());
      const current = activeRecording.current;
      if (current?.id === active.id && !isStopping.current) {
        updateRecording({ ...current, clock: recordingClock(result) });
      }
    } catch (e) {
      const current = activeRecording.current;
      if (current?.id === active.id && !isStopping.current) {
        updateRecording({ ...current, clock: active.clock });
        fail(e);
      }
    } finally {
      isTogglingPause.current = false;
      setTogglingPause(false);
    }
  }

  async function stopRecording(numSpeakers: number | null, reason: "user" | "problem" = "user") {
    if (isStopping.current) return;
    isStopping.current = true;
    const active = activeRecording.current;
    const stoppedId = active?.id ?? meetings.find((m) => m.status === "recording")?.id;
    setStopping(true);
    try {
      if (stoppedId) await annotations.flush(stoppedId).catch(annotationError);
      await pendingHud.current;
      const meta = await api.stopRecording(numSpeakers);
      updateRecording(null);
      setMicSilent(false);
      if (meta === null && stoppedId) {
        automatic.forget(stoppedId);
        annotations.forget(stoppedId);
        jobStatuses.current.set(stoppedId, null);
        clearProgress(stoppedId);
        setMeetings((list) => list.filter((m) => m.id !== stoppedId));
        setSelected((id) => (id === stoppedId ? null : id));
        if (reason === "user") setToast(S.noAudioRecorded);
      }
      if (active?.systemDevice && meta && !meta.online) {
        setToast(S.systemAudioMissing);
      }
    } catch (e) {
      if (stoppedId) automatic.forget(stoppedId);
      fail(e);
    } finally {
      const disableHud = miniHudRef.current;
      updateRecording(null);
      setMicSilent(false);
      updateMiniHud(false);
      if (disableHud) await api.setMiniHud(false).catch(fail);
      isStopping.current = false;
      setStopping(false);
    }
  }

  function toggleMiniHud(enabled: boolean) {
    if (!activeRecording.current || isStopping.current || pendingHud.current) return;
    setChangingHud(true);
    pendingHud.current = api.setMiniHud(enabled).then(updateMiniHud, fail).finally(() => {
      pendingHud.current = null;
      setChangingHud(false);
    });
  }

  const importFile = useCallback(async () => {
    try {
      const path = await openAudioFile({
        multiple: false, directory: false,
        filters: [
          { name: S.audioAndTranscripts, extensions: [...AUDIO_EXTENSIONS, ...TRANSCRIPT_EXTENSIONS] },
          { name: S.audioFiles, extensions: AUDIO_EXTENSIONS },
          { name: S.transcriptFiles, extensions: TRANSCRIPT_EXTENSIONS },
        ],
      });
      if (typeof path !== "string") return;
      const meeting = await (/\.(vtt|srt)$/i.test(path) ? api.importTranscript(path) : api.importAudio(path));
      openMeeting(meeting.id);
    } catch (e) {
      fail(e);
    }
  }, [fail, openMeeting]);

  async function transcribe(id: string, numSpeakers: number | null) {
    try {
      await api.transcribe(id, numSpeakers);
      updateUndoHistory(id, () => EMPTY_UNDO);
    } catch (e) {
      fail(e);
    }
  }

  async function remove(id: string) {
    try {
      await notesSaves.settled(id);
      await annotations.settled(id);
      await api.deleteMeeting(id);
      annotations.forget(id);
      clearAutomaticError(id);
      jobStatuses.current.set(id, null);
      clearProgress(id);
      refreshInbox();
      updateUndoHistory(id, () => EMPTY_UNDO);
      setMeetings((list) => list.filter((m) => m.id !== id));
      setLegacyStrips(({ [id]: _gone, ...rest }) => rest);
      setSelected((current) => current === id ? null : current);
    } catch (e) {
      fail(e);
    }
  }

  const meetingsById = useMemo(() => new Map(meetings.map((meeting) => [meeting.id, meeting])), [meetings]);
  const tagSuggestions = useMemo(() => libraryTags(meetings), [meetings]);
  const meta = meetingsById.get(selected ?? "");
  const activeSearchJump = searchJump?.hit.meeting_id === selected ? searchJump : null;
  const recordingMeta = recording && meetingsById.get(recording.id);
  const paneKind = miniHud ? "recording" : workspace !== "meeting" && !micBlocked && !systemBlocked ? workspace
    : choosePane({ micBlocked, systemBlocked, meta, recordingId: recording?.id ?? null });
  const [narrowViewport, setNarrowViewport] = useState(() => window.matchMedia("(max-width: 760px)").matches);
  useEffect(() => {
    const narrow = window.matchMedia("(max-width: 760px)");
    const adapt = () => {
      setNarrowViewport(narrow.matches);
      setSidebarOpen(!narrow.matches && paneKind !== "recording" && paneKind !== "empty" && !transcriptVisible);
    };
    adapt();
    narrow.addEventListener("change", adapt);
    return () => narrow.removeEventListener("change", adapt);
  }, [paneKind, selected, transcriptVisible]);
  const sidebarToggle = useRef<HTMLButtonElement>(null);
  const showSidebar = useCallback(() => {
    setAskExpanded(false);
    setSidebarOpen(true);
    requestAnimationFrame(() => document.querySelector<HTMLInputElement>("#library input[type=search]")?.focus());
  }, []);
  const closeSidebar = useCallback(() => {
    setSidebarOpen(false);
    sidebarToggle.current?.focus();
  }, []);
  const dockAsk = paneKind === "empty" || paneKind === "transcript";
  const statusId = paneKind === "progress" || paneKind === "status" ? meta?.id : undefined;
  const loadAnnotationId = annotationLoadTarget({
    recordingId: recording?.id,
    stopping,
    statusId,
    hasAnnotations: (id) => Boolean(annotations.get(id)),
    isDeleted: (id) => jobStatuses.current.get(id) === null,
  });
  useEffect(() => {
    if (loadAnnotationId === undefined) return;
    let current = true;
    api.getAnnotations(loadAnnotationId).then((stored) => {
      if (current) openAnnotations(loadAnnotationId, stored);
    }).catch((e) => {
      if (current) setToast(errorText(e));
    });
    return () => { current = false; };
  }, [loadAnnotationId, openAnnotations]);

  const actionItems = useMemo(() => inbox.kind === "ready" ? inbox.items.map((item) => ({
    ...item, completed: annotations.isActionCompleted(item.meeting_id, item.action_key, item.completed),
  })) : [], [inbox, annotations, actionRevision]);
  const carryOver = useMemo(() => ({
    openItems: actionItems.filter((item) => !item.completed), meetingsById,
  }), [actionItems, meetingsById]);
  const openActionCount = carryOver.openItems.length;
  const markCounts = useMemo(() => new Map(meetings.map(({ id }) => {
    const data = annotations.get(id);
    return [id, data ? annotationCount(data) : storedMarkCounts[id] ?? 0];
  })), [meetings, annotations, storedMarkCounts, markRevision]);
  const editSelectedAnnotations = useCallback((edit: (data: MeetingAnnotations) => MeetingAnnotations) => {
    if (selected !== null) editAnnotations(selected, edit);
  }, [editAnnotations, selected]);
  const saveSelectedTags = useCallback(async (tags: string[]) => {
    if (selected !== null) await changeTags(selected, tags);
  }, [changeTags, selected]);
  const flushSelectedAnnotations = useCallback(() => selected === null ? Promise.resolve() : annotations.flush(selected),
    [annotations, selected]);
  const clearSelectedAutomaticError = useCallback(() => {
    if (selected !== null) clearAutomaticError(selected);
  }, [clearAutomaticError, selected]);
  const saveSelectedActionNotes = useCallback((save: ActionNotesSave) => selected === null ? Promise.resolve() : saveActionNotes(selected, save),
    [saveActionNotes, selected]);
  const toggleSelectedAction = useCallback((key: string) => {
    if (selected !== null) toggleAction(selected, key);
  }, [selected, toggleAction]);
  const inboxToggleDisabled = useCallback((item: InboxActionItem) => actionToggleDisabled(item.meeting_id, item.action_key),
    [actionToggleDisabled, actionRevision, transcriptEditRevision]);
  const selectedActionDisabled = useCallback((key: string) => selected !== null && actionToggleDisabled(selected, key),
    [selected, actionToggleDisabled, actionRevision, transcriptEditRevision]);
  const onSelect = useCallback((selection: Selection) => {
    if (window.innerWidth <= 760) setSidebarOpen(false);
    setAskExpanded(false);
    if (selection.kind === "library") {
      setSelected(null);
      setWorkspace("meeting");
      setSearchJump(null);
      paneRef.current?.focus();
    } else if (selection.kind === "inbox" || selection.kind === "ask") {
      setWorkspace(selection.kind);
      setSearchJump(null);
      if (selection.kind === "inbox") refreshInbox();
      paneRef.current?.focus({ preventScroll: true });
    } else if (selection.kind === "askMeeting") {
      openMeeting(selection.id);
      setAskExpanded(true);
    } else if (selection.kind === "hit") {
      openMeeting(selection.hit.meeting_id, selection.hit);
      paneRef.current?.focus({ preventScroll: true });
    } else {
      openMeeting(selection.id);
      paneRef.current?.focus({ preventScroll: true });
    }
  }, [openMeeting, refreshInbox]);
  const recordFromSidebar = useCallback(() => requestConsent(mode), [mode, requestConsent]);
  const statusTools = meta && statusId !== undefined && <>
    <TagEditor tags={meta.tags} suggestions={tagSuggestions} onSave={(tags) => changeTags(statusId, tags)} />
    <BoundScratchpad key={statusId} store={annotations} meetingId={statusId} requireLoaded meeting={meta} carryOver={carryOver}
      reveal={activeSearchJump?.hit.kind === "scratchpad" ? activeSearchJump.sequence : undefined}
      onUpdate={(update) => editAnnotations(statusId, (data) => setScratchpad(data, update(data.scratchpad)))} />
  </>;
  let pane: ReactNode;
  switch (paneKind) {
    case "ask":
      pane = null;
      break;
    case "inbox":
      pane = <ActionInboxPane
        items={actionItems}
        openCount={openActionCount}
        loadState={inbox.kind}
        onRetry={refreshInbox}
        isToggleDisabled={inboxToggleDisabled}
        onToggle={(item) => toggleAction(item.meeting_id, item.action_key)}
        onExport={async (path) => {
          await Promise.all(meetings.flatMap(({ id }) => [notesSaves.settled(id), annotations.settled(id)]));
          return api.exportActionItemsIcs(path, null);
        }}
        onError={fail}
        onNotice={setToast}
        onOpenSource={(target) => {
          openMeeting(target.meetingId, {
            kind: "notes",
            meeting_id: target.meetingId,
            segment_index: target.kind === "citation" ? target.segmentIndex : null,
            timestamp_s: target.kind === "citation" ? target.timestamp : null,
          });
          paneRef.current?.focus({ preventScroll: true });
        }}
      />;
      break;
    case "mic-blocked":
      pane = <MicBlocked onOpen={() => api.openMicSettings().catch(fail)} onDismiss={() => setMicBlocked(false)} />;
      break;
    case "system-blocked":
      pane = (
        <SystemAudioBlocked
          onOpen={() => api.openSystemAudioSettings().catch(fail)}
          onMicOnly={() => requestConsent("in-person")}
          onDismiss={() => setSystemBlocked(false)}
        />
      );
      break;
    case "empty":
      pane = meetings.length ? <MeetingFinder kind="home" meetings={meetings} onSelect={onSelect}
        tasks={inbox.kind === "ready" ? carryOver.openItems : null} progress={progress}
        onCommands={() => setCommandsOpen(true)}
        onRetry={async meeting => {
          if (meeting.status === "failed" && meeting.can_transcribe) await transcribe(meeting.id, meeting.num_speakers);
        }} /> : <EmptyWorkspace mode={mode} onRecord={requestConsent} onImport={importFile} recording={recording !== null || startingRecording || stopping} />;
      break;
    case "recording":
      pane = null;
      break;
    case "recording-elsewhere":
      pane = meta && <RecordingElsewhere key={meta.id} meta={meta} stopping={stopping} onStop={() => stopRecording(null)} />;
      break;
    case "progress":
      pane = meta && <ProgressPane key={meta.id} meta={meta} progress={progress[meta.id]} onCancel={() => api.cancelJob(meta.id).catch(fail)}>{statusTools}</ProgressPane>;
      break;
    case "transcript":
      pane = meta && (
        <TranscriptPane
          key={meta.id}
          meta={meta}
          tagSuggestions={tagSuggestions}
          onTagsChange={saveSelectedTags}
          carryOver={carryOver}
          toolbar={reviewTools}
          onSettings={onSettings}
          onTranscriptVisibility={setTranscriptVisible}
          insertedNote={insertedNote?.id === meta.id ? insertedNote : undefined}
          searchJump={activeSearchJump}
          settings={settings}
          automaticBusy={generating.includes(meta.id)}
          automaticError={automaticErrors[meta.id] ?? null}
          onClearAutomaticError={clearSelectedAutomaticError}
          annotationStore={annotations}
          onAnnotationsLoaded={openAnnotations}
          onAnnotationsStored={replaceAnnotations}
          undoHistory={undoHistory.get(meta.id) ?? EMPTY_UNDO}
          onUndoHistoryChange={updateUndoHistory}
          pendingEdit={transcriptEdits.get(meta.id) ?? null}
          onTranscriptEdit={setTranscriptEdit}
          onAnnotationsChange={editSelectedAnnotations}
          onActionToggle={toggleSelectedAction}
          isActionToggleDisabled={selectedActionDisabled}
          onFlushAnnotations={flushSelectedAnnotations}
          onSaveActionNotes={saveSelectedActionNotes}
          onNotesChanged={refreshInbox}
          onError={fail}
          onNotice={setToast}
          onTranscribe={(n) => transcribe(meta.id, n)}
          onDelete={() => remove(meta.id)}
          onMetaChanged={(m) => {
            setMeetings((list) => upsert(list, m));
            if (m.title !== meta.title) refreshInbox();
          }}
        />
      );
      break;
    case "status":
      pane = meta && <StatusPane key={meta.id} meta={meta} onTranscribe={(n) => transcribe(meta.id, n)} onDelete={() => remove(meta.id)}>{statusTools}</StatusPane>;
      break;
    default: {
      const _exhaustive: never = paneKind;
      pane = _exhaustive;
    }
  }

  useEffect(() => {
    if (miniHud) return;
    function shortcut(event: KeyboardEvent) {
      if (event.defaultPrevented || event.isComposing || event.altKey || event.shiftKey ||
          !(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== "k" ||
          paneRef.current?.closest("[inert]") || document.querySelector("dialog[open]")) return;
      event.preventDefault();
      setCommandsOpen(true);
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [miniHud]);

  const showLibrary = sidebarOpen && !(dockAsk && askExpanded);
  const recordDisabled = !!recording || startingRecording || stopping;
  const needsRetentionNotice = settings !== null && !settings.retention_notice_answered;
  return (
    <>
      <div className={miniHud ? "app mini-hud" : "app"} inert={needsRetentionNotice || undefined}>
        {!miniHud && commandsOpen && <CommandPalette kind="palette" meetings={meetings} onSelect={onSelect}
          onDismiss={() => setCommandsOpen(false)} commands={[
            { label: S.recordOnline, keywords: "start meeting recording", icon: "online", disabled: recordDisabled, run: () => requestConsent("online") },
            { label: S.recordInPerson, keywords: "start meeting recording", icon: "mic", disabled: recordDisabled, run: () => requestConsent("in-person") },
            { label: S.importFile, icon: "import", run: importFile },
            { label: S.actionInbox, icon: "check", run: () => onSelect({ kind: "inbox" }) },
            { label: theme === "dark" ? S.switchToLight : S.switchToDark, keywords: "theme toggle", icon: theme === "dark" ? "sun" : "moon", run: onThemeToggle },
            { label: S.settings, icon: "settings", run: onSettings },
          ]} />}
        {!miniHud && <Sidebar
          open={showLibrary}
          onClose={closeSidebar}
          meetings={meetings}
          tags={tagSuggestions}
          selected={workspace === "meeting" ? selected : null}
          inboxOpen={paneKind === "inbox"}
          askOpen={paneKind === "ask"}
          openActionCount={inbox.kind === "ready" ? openActionCount : null}
          recording={recording !== null}
          starting={startingRecording || stopping}
          mode={recording ? (recording.systemDevice ? "online" : "in-person") : mode}
          progress={progress}
          legacyStrips={legacyStrips}
          theme={theme}
          onThemeToggle={onThemeToggle}
          markCounts={markCounts}
          onSelect={onSelect}
          onModeChange={changeMode}
          onRecord={recordFromSidebar}
          onImport={importFile}
          onSettings={onSettings}
        />}
        {!miniHud && showLibrary && <button className="drawer-shade" aria-label="Dismiss library" onClick={closeSidebar} />}
        <div className="desk" data-asking={dockAsk && askExpanded || undefined}
          inert={(!miniHud && showLibrary && narrowViewport) || undefined}>
          {!miniHud && <header className="desk-bar">
            <button ref={sidebarToggle} className="icon-btn" aria-label="Toggle library" aria-expanded={showLibrary}
              aria-controls="library" onClick={showLibrary ? closeSidebar : showSidebar}><Icon name="lanes" /></button>
            {!showLibrary && <BrandMark active size={24} />}
            <button className="btn btn-quiet compact library-link" onClick={() => onSelect({ kind: "library" })}>Library</button>
            {paneKind === "transcript" && <div className="desk-tools" ref={setReviewTools} />}
            {paneKind === "empty" && meetings.length > 0 && !showLibrary && <>
              <button className="btn btn-quiet compact desk-import" onClick={importFile}><Icon name="import" />{S.importFile}</button>
              <select aria-label={S.recordingMode} value={mode} disabled={!!recording || startingRecording || stopping}
                onChange={(event) => changeMode(event.target.value === "online" ? "online" : "in-person")}>
                <option value="online">{S.online}</option>
                <option value="in-person">{S.inPerson}</option>
              </select>
              <button className="btn btn-primary" disabled={!!recording || startingRecording || stopping} onClick={recordFromSidebar}>New meeting</button>
            </>}
            {recordingMeta && paneKind !== "recording" &&
              <button className="btn btn-mark compact" onClick={() => openMeeting(recordingMeta.id)}>Return to recording</button>}
          </header>}
          <main className="pane" ref={paneRef} tabIndex={-1} hidden={paneKind === "ask" || paneKind === "recording"}>
            {pane}
          </main>
          {(dockAsk || paneKind === "ask") && (
            <div className={dockAsk ? "ask-dock" : "ask-full"}>
              <AskPane currentMeeting={meta} docked={dockAsk} expanded={askExpanded} onExpand={setAskExpanded}
                turns={askTurns} onTurnsChange={setAskTurns}
                onInsert={(id, answer) => {
                  if (paneKind !== "transcript" || meta?.id !== id || !annotations.get(id) || transcriptEdits.has(id)) {
                    setToast("Wait for the meeting to finish loading or saving, then try again.");
                    return false;
                  }
                  editAnnotations(id, data => setScratchpad(data, data.scratchpad ? data.scratchpad + "\n\n" + answer : answer));
                  setInsertedNote(previous => ({ id, sequence: (previous?.sequence ?? 0) + 1 }));
                  if (window.innerWidth <= 680) setAskExpanded(false);
                  return true;
                }} onCitation={(citation) => {
                const meeting = meetings.find(({ id }) => id === citation.meeting_id);
                if (!meeting) {
                  setToast(S.askMissingMeeting);
                  return;
                }
                openMeeting(meeting.id, {
                  kind: meeting.status !== "ready" ? "scratchpad" : citation.segment_index === null && citation.timestamp_s === null ? "notes" : "transcript",
                  meeting_id: meeting.id,
                  segment_index: citation.segment_index,
                  timestamp_s: citation.timestamp_s,
                });
                paneRef.current?.focus({ preventScroll: true });
              }} />
            </div>
          )}
          {recording && recordingMeta && (
            <div className="pane capture-pane" hidden={paneKind !== "recording"}>
              <RecordingPane
                key={recordingMeta.id}
                meeting={recordingMeta}
                tagSuggestions={tagSuggestions}
                onTagsChange={(tags) => changeTags(recordingMeta.id, tags)}
                carryOver={carryOver}
                visible={paneKind === "recording"}
                annotationStore={annotations}
                onAnnotationsChange={editAnnotations}
                device={recording.device}
                systemDevice={recording.systemDevice}
                live={recording.live}
                clock={recording.clock}
                speakers={recording.speakers}
                onSpeakersChange={(n) => {
                  const current = activeRecording.current;
                  if (current) updateRecording({ ...current, speakers: n });
                }}
                onTogglePause={toggleRecordingPause}
                togglingPause={togglingPause}
                miniHud={miniHud}
                changingHud={changingHud}
                onMiniHud={toggleMiniHud}
                onStop={stopRecording}
                stopping={stopping}
                micSilent={micSilent}
                onOpenMicSettings={() => api.openMicSettings().catch(fail)}
                onOpenSystemSettings={() => api.openSystemAudioSettings().catch(fail)}
              />
            </div>
          )}
        </div>
      </div>
      {consent && (
        <Confirm
          title={S.consentTitle}
          body={consentText(consent.info, consent.destination)}
          confirmLabel={consent.destination ? "Agree to notes transfer and record" : S.consentConfirm}
          focusCancel
          onConfirm={() => startRecording(consent)}
          onCancel={() => setConsent(null)}
        />
      )}
      {settings && needsRetentionNotice && (
        <RetentionNotice retention={settings.retention} onAnswered={onSettingsChange} />
      )}
      {toast && <Toast message={toast.message} revision={toast.revision} onClose={closeToast} />}
    </>
  );
}

const WORKFLOW_ICONS: IconName[] = ["flag", "lanes", "arrow"];

function EmptyWorkspace({ mode, onRecord, onImport, recording }: {
  mode: RecordingMode;
  onRecord: (mode: RecordingMode) => void;
  onImport: () => void;
  recording: boolean;
}) {
  const alternateMode: RecordingMode = mode === "online" ? "in-person" : "online";
  return (
    <div className="pane-body empty-workspace">
      <div className="empty-intro">
        <span className="empty-symbol"><BrandMark size={32} /></span>
        <h1>{S.emptyTitle}</h1>
        <p>{S.empty}</p>
        <div className="actions-row">
          {[mode, alternateMode].map((option) => (
            <button key={option} className={option === mode ? "btn btn-primary" : "btn btn-secondary"}
              disabled={recording} onClick={() => onRecord(option)}>
              <Icon name={option === "online" ? "online" : "mic"} />{option === "online" ? S.recordOnline : S.recordInPerson}
            </button>
          ))}
          <button className="btn btn-secondary" onClick={onImport}><Icon name="import" />{S.importFile}</button>
        </div>
      </div>
      <ol className="empty-workflow">
        {S.workflow.map(({ title, body }, index) => (
          <li key={title}>
            <Icon name={WORKFLOW_ICONS[index]} size={19} />
            <h2>{title}</h2>
            <p>{body}</p>
          </li>
        ))}
      </ol>
    </div>
  );
}

function sameActions(before: MeetingAnnotations, after: MeetingAnnotations) {
  const a = before.completedActions;
  const b = after.completedActions;
  return a === b || (a.length === b.length && a.every((key, index) => key === b[index]));
}

function upsert(list: Meta[], meta: Meta): Meta[] {
  return [meta, ...list.filter((m) => m.id !== meta.id)].sort(newestFirst);
}

const newestFirst = (a: Meta, b: Meta) => b.created_at - a.created_at || b.id.localeCompare(a.id, "en", { numeric: true });
