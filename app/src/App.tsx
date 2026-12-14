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
import { ActionInboxPane } from "./components/ActionInboxPane";
import { AskPane } from "./components/AskPane";
import { BrandMark } from "./components/BrandMark";
import { Confirm } from "./components/Confirm";
import { Icon, type IconName } from "./components/Icon";
import { MicBlocked, RecordingElsewhere, RecordingPane, SystemAudioBlocked } from "./components/RecordingPane";
import { ProgressPane } from "./components/ProgressPane";
import { RetentionNotice } from "./components/RetentionNotice";
import { Scratchpad } from "./components/Scratchpad";
import { SettingsDialog } from "./components/SettingsDialog";
import { SetupScreen } from "./components/SetupScreen";
import { Sidebar } from "./components/Sidebar";
import { StatusPane } from "./components/StatusPane";
import { TagEditor } from "./components/TagEditor";
import { Toast } from "./components/Toast";
import { TranscriptPane } from "./components/TranscriptPane";
import { meetingTitle } from "./format";
import { consentText } from "./lib/consent";
import { annotationCount, createAnnotationStore, EMPTY_ANNOTATIONS, pendingLegacyMarkCounts, setScratchpad } from "./lib/annotations";
import { glossaryTermKey } from "./lib/glossarySuggest";
import { createLatestRequest } from "./lib/latestRequest";
import type { SearchJump } from "./lib/search";
import { choosePane } from "./lib/pane";
import { isProblem, reactTo, recordingStartReaction, type Reaction } from "./lib/recording";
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
const THEME_KEY = "meeting-annotator:theme";

type Theme = "light" | "dark";

function loadTheme(): Theme {
  if (typeof window === "undefined") return "light";
  const query = new URLSearchParams(window.location.search).get("theme");
  if (query === "light" || query === "dark") return query;
  try {
    const saved = localStorage.getItem(THEME_KEY);
    if (saved === "light" || saved === "dark") return saved;
  } catch {
  }
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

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
  const [setupError, setSetupError] = useState<string | null>(null);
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
  function toggleTheme() {
    setTheme((current) => {
      const next: Theme = current === "dark" ? "light" : "dark";
      try {
        localStorage.setItem(THEME_KEY, next);
      } catch {
      }
      return next;
    });
  }
  const check = useCallback(() => {
    return api.setupStatus().then((models) => {
      setMissing(models);
      if (models.length === 0) setReady(true);
      setSetupError(null);
    }).catch((e) => setSetupError(errorText(e)));
  }, []);
  useEffect(() => {
    void check();
    settingsSaves.enqueue("preferences", async () => setSettings(await api.getSettings()))
      .catch((e) => setSetupError(errorText(e)));
    void refreshProcessing();
  }, [check, settingsSaves]);

  async function refreshProcessing() {
    const isCurrent = processingRequest.current.start();
    setProcessing(null);
    setProcessingError(null);
    await api.processingInfo().then(
      (info) => { if (isCurrent()) setProcessing(info); },
      (e) => { if (isCurrent()) setProcessingError(errorText(e)); },
    );
  }

  async function openSettings() {
    await settingsSaves.settled("preferences");
    setSettingsOpen(true);
    void refreshProcessing();
  }

  async function saveSettings(next: Settings) {
    await settingsSaves.enqueue("preferences", async () => setSettings(await api.saveSettings(next)));
    await Promise.all([refreshProcessing(), check()]);
    setSettingsOpen(false);
  }

  function addGlossaryTerm(term: string) {
    return settingsSaves.enqueue("preferences", async () => {
      const latest = await api.getSettings();
      const key = glossaryTermKey(term);
      if (latest.glossary.some((entry) => glossaryTermKey(entry) === key)) {
        setSettings(latest);
        return;
      }
      setSettings(await api.saveSettings({ ...latest, glossary: [...latest.glossary, term] }));
    });
  }

  async function updateApiKey(key: string | null) {
    await (key === null ? api.clearApiKey() : api.setApiKey(key));
    await Promise.all([refreshProcessing(), check()]);
  }

  if (missing === null) return setupError ? <p className="empty error-text">{setupError}</p> : null;
  return (
    <>
      {ready ? (
        <Main settings={settings} provider={processing?.provider} theme={theme} onThemeToggle={toggleTheme} onSettings={openSettings}
          onSettingsChange={setSettings} onAddGlossaryTerm={addGlossaryTerm} />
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
          onKeyChange={updateApiKey}
          onOpenLogs={api.openLogsFolder}
          onCancel={() => setSettingsOpen(false)}
        />
      )}
      {setupError && <Toast message={setupError} onClose={() => setSetupError(null)} />}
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
  mode: RecordingMode;
  info: ProcessingInfo;
}

function Main({ settings, provider, theme, onThemeToggle, onSettings, onSettingsChange, onAddGlossaryTerm }: {
  settings: Settings | null;
  provider: ProcessingInfo["provider"] | undefined;
  theme: Theme;
  onThemeToggle: () => void;
  onSettings: () => void;
  onSettingsChange: (settings: Settings) => void;
  onAddGlossaryTerm: (term: string) => Promise<void>;
}) {
  const [meetings, setMeetings] = useState<Meta[]>([]);
  const [selected, setSelected] = useState(initialPreview?.selected ?? null);
  const [workspace, setWorkspace] = useState<"meeting" | "inbox" | "ask">(initialPreview?.inboxOpen ? "inbox" : "meeting");
  const [inbox, setInbox] = useState<
    { kind: "loading" | "failed" } | { kind: "ready"; items: InboxActionItem[] }
  >({ kind: "loading" });
  const [inboxRevision, setInboxRevision] = useState(0);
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
  const [changingHud, setChangingHud] = useState(false);
  const pendingHud = useRef<Promise<void> | null>(null);
  const [progress, setProgress] = useState<Record<string, JobProgress>>({});
  const [toast, setToast] = useState<string | null>(null);
  const [micBlocked, setMicBlocked] = useState(false);
  const [systemBlocked, setSystemBlocked] = useState(false);
  const [mode, setMode] = useState<RecordingMode>(loadMode);
  const [legacyStrips, setLegacyStrips] = useState<Record<string, Strip>>({});
  const [annotations] = useState(() => createAnnotationStore(api.saveAnnotations));
  const [undoHistory, setUndoHistory] = useState(() => new Map<string, readonly TextUndo[]>());
  const [transcriptEdits] = useState(() => new Map<string, PendingTranscriptEdit>());
  const [, renderTranscriptEdits] = useState(0);
  const [storedMarkCounts, setStoredMarkCounts] = useState<Record<string, number>>({});
  const paneRef = useRef<HTMLElement>(null);
  const [, renderAnnotations] = useState(0);

  useEffect(() => { paneRef.current?.scrollTo(0, 0); }, [selected, workspace]);

  const annotationError = useCallback((e: unknown) => setToast(S.annotationSaveFailed(errorText(e))), []);
  const refreshInbox = useCallback(() => setInboxRevision((revision) => revision + 1), []);

  const openAnnotations = useCallback((id: string, stored: MeetingAnnotations) => {
    if (annotations.get(id)) return;
    void annotations.open(id, stored)?.then(refreshInbox, annotationError);
    renderAnnotations((revision) => revision + 1);
  }, [annotations, annotationError, refreshInbox]);

  const replaceAnnotations = useCallback((id: string, stored: MeetingAnnotations) => {
    annotations.replace(id, stored);
    renderAnnotations((revision) => revision + 1);
  }, [annotations]);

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

  function editAnnotations(id: string, edit: (data: MeetingAnnotations) => MeetingAnnotations) {
    const active = transcriptEdits.get(id);
    if (active && active !== "text") return;
    void annotations.edit(id, edit)?.then(refreshInbox, annotationError);
    renderAnnotations((revision) => revision + 1);
  }

  function actionToggleDisabled(id: string, key: string) {
    const active = transcriptEdits.get(id);
    return (active !== undefined && active !== "text") || annotations.isActionPending(id, key);
  }

  function toggleAction(id: string, key: string) {
    if (actionToggleDisabled(id, key)) return;
    const save = annotations.toggleAction({
      id, key,
      load: async () => (await api.getMeeting(id)).annotations,
      toggle: () => api.toggleMeetingAction(id, key),
    });
    if (!save) return;
    renderAnnotations((revision) => revision + 1);
    void save.catch(annotationError).finally(() => {
      renderAnnotations((revision) => revision + 1);
      refreshInbox();
    });
  }

  function openMeeting(id: string, hit?: SearchJump["hit"]) {
    setWorkspace("meeting");
    setSelected(id);
    setSearchJump((previous) => hit ? { hit, sequence: (previous?.sequence ?? 0) + 1 } : null);
  }

  function changeMode(next: RecordingMode) {
    setMode(next);
    try {
      localStorage.setItem(MODE_KEY, next);
    } catch {
    }
  }
  function show({ blocked, toast }: Reaction) {
    if (blocked === "mic") setMicBlocked(true);
    if (blocked === "system") setSystemBlocked(true);
    if (toast !== null) setToast(toast);
  }
  const fail = (e: unknown) => setToast(errorText(e));
  async function changeTags(id: string, tags: string[]) {
    try {
      const updated = await api.setMeetingTags(id, tags);
      setMeetings((list) => list.map((meeting) => meeting.id === id ? { ...meeting, tags: updated.tags } : meeting));
    } catch (error) {
      fail(error);
    }
  }
  useEffect(() => {
    let current = true;
    const timer = setTimeout(() => {
      void api.listActionItems().then(
        (items) => { if (current) setInbox({ kind: "ready", items }); },
        () => { if (current) setInbox({ kind: "failed" }); },
      );
    }, 80);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [meetings, inboxRevision]);
  useEvent(events.notesDone, refreshInbox);
  useEffect(() => {
    let active = true;
    api.listMeetings().then(async ({ meetings: list, annotation_counts }) => {
      if (!active) return;
      setStoredMarkCounts({ ...pendingLegacyMarkCounts(), ...annotation_counts });
      setMeetings((previous) => {
        const updated = new Set(previous.map((m) => m.id));
        return [...previous, ...list.filter((m) => !updated.has(m.id))].sort(newestFirst);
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
    setMeetings((list) => upsert(list, meta));
    if (meta.status === "queued") {
      setProgress(({ [meta.id]: _stale, ...rest }) => rest);
    }
  });
  useEvent(events.jobProgress, (p) => setProgress((all) => ({ ...all, [p.id]: p })));
  useEvent(events.recordingError, (event) => {
    if (starting.current) {
      starting.current.push(event);
    } else if (event.id === activeRecording.current?.id) {
      handleRecordingReaction(reactTo(event.problem));
    }
  });

  function handleRecordingReaction(reaction: Reaction) {
    show(reaction);
    if (reaction.stop) void stopRecording(activeRecording.current?.speakers ?? null);
  }

  function updateRecording(next: Recording | null) {
    activeRecording.current = next;
    setRecording(next);
  }

  async function requestConsent(recordMode: RecordingMode) {
    if (consentRequest.current || consent || starting.current || activeRecording.current || isStopping.current) return;
    consentRequest.current = true;
    try {
      setConsent({ mode: recordMode, info: await api.processingInfo() });
    } catch (e) {
      fail(e);
    } finally {
      consentRequest.current = false;
    }
  }

  async function startRecording(confirmed: RecordingConsent) {
    if (starting.current || activeRecording.current || isStopping.current) return;
    const earlyErrors: RecordingError[] = [];
    starting.current = earlyErrors;
    setStartingRecording(true);
    setConsent(null);
    setMicBlocked(false);
    setSystemBlocked(false);
    try {
      const started = await api.startRecording(meetingTitle(new Date()), confirmed.mode, true);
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

  async function stopRecording(numSpeakers: number | null) {
    if (isStopping.current) return;
    isStopping.current = true;
    const active = activeRecording.current;
    const stoppedId = active?.id ?? meetings.find((m) => m.status === "recording")?.id;
    setStopping(true);
    try {
      if (stoppedId) await annotations.flush(stoppedId).catch(annotationError);
      await pendingHud.current;
      const meta = await api.stopRecording(numSpeakers);
      if (meta === null && stoppedId) {
        annotations.forget(stoppedId);
        setMeetings((list) => list.filter((m) => m.id !== stoppedId));
        setSelected((id) => (id === stoppedId ? null : id));
      }
      if (active?.systemDevice && meta && !meta.online) {
        setToast(S.systemAudioMissing);
      }
    } catch (e) {
      fail(e);
    } finally {
      await api.setMiniHud(false).catch(fail);
      setMiniHud(false);
      updateRecording(null);
      isStopping.current = false;
      setStopping(false);
    }
  }

  function toggleMiniHud(enabled: boolean) {
    if (!activeRecording.current || isStopping.current || pendingHud.current) return;
    setChangingHud(true);
    pendingHud.current = api.setMiniHud(enabled).then(setMiniHud, fail).finally(() => {
      pendingHud.current = null;
      setChangingHud(false);
    });
  }

  async function importFile() {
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
  }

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
  const statusId = paneKind === "progress" || paneKind === "status" ? meta?.id : undefined;
  const loadAnnotationId = [recording?.id, statusId].find((id) => id !== undefined && !annotations.get(id));
  useEffect(() => {
    if (loadAnnotationId === undefined) return;
    let current = true;
    api.getMeeting(loadAnnotationId).then(({ annotations: stored }) => {
      if (current) openAnnotations(loadAnnotationId, stored);
    }).catch((e) => {
      if (current) setToast(errorText(e));
    });
    return () => { current = false; };
  }, [loadAnnotationId, openAnnotations]);

  const actionItems = inbox.kind === "ready" ? inbox.items.map((item) => ({
    ...item, completed: annotations.isActionCompleted(item.meeting_id, item.action_key, item.completed),
  })) : [];
  const openItems = actionItems.filter((item) => !item.completed);
  const carryOver = { openItems, meetingsById };
  const openActionCount = openItems.length;
  const statusAnnotations = statusId === undefined ? undefined : annotations.get(statusId);
  const statusTools = meta && statusId !== undefined && <>
    <TagEditor tags={meta.tags} suggestions={tagSuggestions} onSave={(tags) => changeTags(statusId, tags)} />
    {statusAnnotations && <Scratchpad key={statusId} meeting={meta} carryOver={carryOver} value={statusAnnotations.scratchpad}
      reveal={activeSearchJump?.hit.kind === "scratchpad" ? activeSearchJump.sequence : undefined}
      onUpdate={(update) => editAnnotations(statusId, (data) => setScratchpad(data, update(data.scratchpad)))} />}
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
        isToggleDisabled={(item) => actionToggleDisabled(item.meeting_id, item.action_key)}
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
      pane = <EmptyWorkspace mode={mode} onRecord={requestConsent} onImport={importFile} recording={recording !== null || startingRecording || stopping} />;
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
          onTagsChange={(tags) => changeTags(meta.id, tags)}
          carryOver={carryOver}
          searchJump={activeSearchJump}
          settings={settings}
          onAddGlossaryTerm={async (term) => {
            await onAddGlossaryTerm(term);
            setToast(S.glossaryTermAdded(term));
          }}
          annotations={annotations.get(meta.id) ?? EMPTY_ANNOTATIONS}
          onAnnotationsLoaded={openAnnotations}
          onAnnotationsStored={replaceAnnotations}
          undoHistory={undoHistory.get(meta.id) ?? EMPTY_UNDO}
          onUndoHistoryChange={updateUndoHistory}
          pendingEdit={transcriptEdits.get(meta.id) ?? null}
          onTranscriptEdit={setTranscriptEdit}
          onAnnotationsChange={(edit) => editAnnotations(meta.id, edit)}
          onActionToggle={(key) => toggleAction(meta.id, key)}
          isActionToggleDisabled={(key) => actionToggleDisabled(meta.id, key)}
          onFlushAnnotations={() => annotations.flush(meta.id)}
          onNotesChanged={refreshInbox}
          onError={fail}
          onNotice={setToast}
          onTranscribe={(n) => transcribe(meta.id, n)}
          onDelete={() => remove(meta.id)}
          onMetaChanged={(m) => setMeetings((list) => upsert(list, m))}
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

  const needsRetentionNotice = settings !== null && !settings.retention_notice_answered;
  return (
    <>
      <div className={miniHud ? "app mini-hud" : "app"} inert={needsRetentionNotice || undefined}>
        {!miniHud && <Sidebar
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
          provider={provider}
          theme={theme}
          onThemeToggle={onThemeToggle}
          markCounts={new Map(meetings.map(({ id }) => {
            const data = annotations.get(id);
            return [id, data ? annotationCount(data) : storedMarkCounts[id] ?? 0];
          }))}
          onSelect={(selection) => {
            if (selection.kind === "inbox" || selection.kind === "ask") {
              setWorkspace(selection.kind);
              setSearchJump(null);
              if (selection.kind === "inbox") refreshInbox();
              paneRef.current?.focus({ preventScroll: true });
            } else if (selection.kind === "hit") {
              openMeeting(selection.hit.meeting_id, selection.hit);
              paneRef.current?.focus({ preventScroll: true });
            } else {
              openMeeting(selection.id);
              if (selection.fromDrawer) paneRef.current?.focus({ preventScroll: true });
            }
          }}
          onModeChange={changeMode}
          onRecord={() => requestConsent(mode)}
          onImport={importFile}
          onSettings={onSettings}
        />}
        <main className="pane" ref={paneRef} tabIndex={-1}>
          <div hidden={paneKind !== "ask"}>
            <AskPane currentMeeting={meta} onCitation={(citation) => {
              const meeting = meetings.find(({ id }) => id === citation.meeting_id);
              if (!meeting) {
                setToast(S.askMissingMeeting);
                return;
              }
              openMeeting(meeting.id, {
                kind: meeting.status !== "ready" ? "scratchpad" : citation.segment_index === null ? "notes" : "transcript",
                meeting_id: meeting.id,
                segment_index: citation.segment_index,
                timestamp_s: citation.timestamp_s,
              });
              paneRef.current?.focus({ preventScroll: true });
            }} />
          </div>
          {recording && recordingMeta && (
            <div hidden={paneKind !== "recording"}>
              <RecordingPane
                key={recordingMeta.id}
                meeting={recordingMeta}
                tagSuggestions={tagSuggestions}
                onTagsChange={(tags) => changeTags(recordingMeta.id, tags)}
                carryOver={carryOver}
                visible={paneKind === "recording"}
                annotations={annotations.get(recordingMeta.id)}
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
                onOpenSystemSettings={() => api.openSystemAudioSettings().catch(fail)}
              />
            </div>
          )}
          {pane}
        </main>
      </div>
      {consent && (
        <Confirm
          title={S.consentTitle}
          body={consentText(consent.info, settings?.notes_api_base_url)}
          confirmLabel={S.consentConfirm}
          focusCancel
          onConfirm={() => startRecording(consent)}
          onCancel={() => setConsent(null)}
        />
      )}
      {settings && needsRetentionNotice && (
        <RetentionNotice retention={settings.retention} onAnswered={onSettingsChange} onError={fail} />
      )}
      {toast && <Toast message={toast} onClose={() => setToast(null)} />}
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
            <button key={option} className={option === mode ? "btn btn-danger" : "btn btn-secondary"}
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

function upsert(list: Meta[], meta: Meta): Meta[] {
  return [meta, ...list.filter((m) => m.id !== meta.id)].sort(newestFirst);
}

const newestFirst = (a: Meta, b: Meta) => b.created_at - a.created_at || b.id.localeCompare(a.id, "en", { numeric: true });
