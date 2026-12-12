import { useCallback, useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  api,
  errorText,
  events,
  type JobProgress,
  type Meta,
  type MissingModel,
  type ProcessingInfo,
  type RecordingError,
  type RecordingMode,
  type Settings,
} from "./api";
import { Confirm } from "./components/Confirm";
import { MicBlocked, RecordingElsewhere, RecordingPane, SystemAudioBlocked } from "./components/RecordingPane";
import { ProgressPane } from "./components/ProgressPane";
import { RetentionNotice } from "./components/RetentionNotice";
import { SettingsDialog } from "./components/SettingsDialog";
import { SetupScreen } from "./components/SetupScreen";
import { Sidebar } from "./components/Sidebar";
import { StatusPane } from "./components/StatusPane";
import { Toast } from "./components/Toast";
import { TranscriptPane } from "./components/TranscriptPane";
import { meetingTitle } from "./format";
import { consentText } from "./lib/consent";
import { createLatestRequest } from "./lib/latestRequest";
import { choosePane } from "./lib/pane";
import { isProblem, reactTo, recordingStartReaction, type Reaction } from "./lib/recording";
import type { Strip } from "./lib/timeline";
import { S } from "./strings";
import { useEvent } from "./useEvent";

const AUDIO_EXTENSIONS = ["wav", "mp3", "m4a", "aac", "mp4", "flac", "ogg"];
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
  const [setupError, setSetupError] = useState<string | null>(null);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [processing, setProcessing] = useState<ProcessingInfo | null>(null);
  const [processingError, setProcessingError] = useState<string | null>(null);
  const processingRequest = useRef(createLatestRequest());
  const check = useCallback(() => {
    return api.setupStatus().then((models) => {
      setMissing(models);
      if (models.length === 0) setReady(true);
      setSetupError(null);
    }).catch((e) => setSetupError(errorText(e)));
  }, []);
  useEffect(() => {
    void check();
    api.getSettings().then(setSettings).catch((e) => setSetupError(errorText(e)));
  }, [check]);

  async function refreshProcessing() {
    const isCurrent = processingRequest.current.start();
    setProcessing(null);
    setProcessingError(null);
    await api.processingInfo().then(
      (info) => { if (isCurrent()) setProcessing(info); },
      (e) => { if (isCurrent()) setProcessingError(errorText(e)); },
    );
  }

  function openSettings() {
    setSettingsOpen(true);
    void refreshProcessing();
  }

  async function saveSettings(next: Settings) {
    setSettings(await api.saveSettings(next));
    await Promise.all([refreshProcessing(), check()]);
    setSettingsOpen(false);
  }

  async function updateApiKey(key: string | null) {
    await (key === null ? api.clearApiKey() : api.setApiKey(key));
    await Promise.all([refreshProcessing(), check()]);
  }

  if (missing === null) return setupError ? <p className="empty error-text">{setupError}</p> : null;
  return (
    <>
      {ready ? (
        <Main settings={settings} onSettings={openSettings} onSettingsChange={setSettings} />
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
  startedAt: number;
  speakers: number | null;
}

interface RecordingConsent {
  mode: RecordingMode;
  info: ProcessingInfo;
}

function Main({ settings, onSettings, onSettingsChange }: {
  settings: Settings | null;
  onSettings: () => void;
  onSettingsChange: (settings: Settings) => void;
}) {
  const [meetings, setMeetings] = useState<Meta[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [recording, setRecording] = useState<Recording | null>(null);
  const activeRecording = useRef<Recording | null>(null);
  const starting = useRef<RecordingError[] | null>(null);
  const [startingRecording, setStartingRecording] = useState(false);
  const consentRequest = useRef(false);
  const [consent, setConsent] = useState<RecordingConsent | null>(null);
  const [stopping, setStopping] = useState(false);
  const isStopping = useRef(false);
  const [progress, setProgress] = useState<Record<string, JobProgress>>({});
  const [toast, setToast] = useState<string | null>(null);
  const [micBlocked, setMicBlocked] = useState(false);
  const [systemBlocked, setSystemBlocked] = useState(false);
  const [mode, setMode] = useState<RecordingMode>(loadMode);
  const [legacyStrips, setLegacyStrips] = useState<Record<string, Strip>>({});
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
  useEffect(() => {
    let active = true;
    api.listMeetings().then(async (list) => {
      if (!active) return;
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
      updateRecording({
        id: started.meta.id,
        device: started.device,
        systemDevice: started.system_device,
        live: started.live,
        startedAt: Date.now(),
        speakers: null,
      });
      setSelected(started.meta.id);
      const reaction = recordingStartReaction(started.meta.id, earlyErrors);
      if (reaction) handleRecordingReaction(reaction);
    } catch (e) {
      show(reactTo(isProblem(e) ? e : { kind: "other", message: errorText(e) }));
    } finally {
      starting.current = null;
      setStartingRecording(false);
    }
  }

  async function stopRecording(numSpeakers: number | null) {
    if (isStopping.current) return;
    isStopping.current = true;
    const active = activeRecording.current;
    const stoppedId = active?.id ?? meetings.find((m) => m.status === "recording")?.id;
    setStopping(true);
    try {
      const meta = await api.stopRecording(numSpeakers);
      if (meta === null && stoppedId) {
        setMeetings((list) => list.filter((m) => m.id !== stoppedId));
        setSelected((id) => (id === stoppedId ? null : id));
      }
      if (active?.systemDevice && meta && !meta.online) {
        setToast(S.systemAudioMissing);
      }
    } catch (e) {
      fail(e);
    } finally {
      updateRecording(null);
      isStopping.current = false;
      setStopping(false);
    }
  }

  async function importFile() {
    try {
      const path = await open({ multiple: false, directory: false, filters: [{ name: S.audioFiles, extensions: AUDIO_EXTENSIONS }] });
      if (typeof path !== "string") return;
      setSelected((await api.importAudio(path)).id);
    } catch (e) {
      fail(e);
    }
  }

  async function transcribe(id: string, numSpeakers: number | null) {
    try {
      await api.transcribe(id, numSpeakers);
    } catch (e) {
      fail(e);
    }
  }

  async function remove(id: string) {
    try {
      await api.deleteMeeting(id);
      setMeetings((list) => list.filter((m) => m.id !== id));
      setLegacyStrips(({ [id]: _gone, ...rest }) => rest);
      setSelected(null);
    } catch (e) {
      fail(e);
    }
  }

  const meta = meetings.find((m) => m.id === selected);
  let pane;
  switch (choosePane({ micBlocked, systemBlocked, meta, recordingId: recording?.id ?? null })) {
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
      pane = <p className="empty lead">{S.empty}</p>;
      break;
    case "recording":
      pane = recording && meta && (
        <RecordingPane
          title={meta.title}
          device={recording.device}
          systemDevice={recording.systemDevice}
          live={recording.live}
          startedAt={recording.startedAt}
          speakers={recording.speakers}
          onSpeakersChange={(n) => updateRecording({ ...recording, speakers: n })}
          onStop={stopRecording}
          stopping={stopping}
          onOpenSystemSettings={() => api.openSystemAudioSettings().catch(fail)}
        />
      );
      break;
    case "recording-elsewhere":
      pane = meta && <RecordingElsewhere key={meta.id} meta={meta} stopping={stopping} onStop={() => stopRecording(null)} />;
      break;
    case "progress":
      pane = meta && <ProgressPane meta={meta} progress={progress[meta.id]} onCancel={() => api.cancelJob(meta.id).catch(fail)} />;
      break;
    case "transcript":
      pane = meta && (
        <TranscriptPane
          key={meta.id}
          meta={meta}
          settings={settings}
          onError={fail}
          onNotice={setToast}
          onTranscribe={(n) => transcribe(meta.id, n)}
          onDelete={() => remove(meta.id)}
          onMetaChanged={(m) => setMeetings((list) => upsert(list, m))}
        />
      );
      break;
    case "status":
      pane = meta && <StatusPane key={meta.id} meta={meta} onTranscribe={(n) => transcribe(meta.id, n)} onDelete={() => remove(meta.id)} />;
      break;
  }

  return (
    <div className="app">
      <Sidebar
        meetings={meetings}
        selected={selected}
        recording={recording !== null}
        starting={startingRecording || stopping || consent !== null}
        mode={mode}
        progress={progress}
        legacyStrips={legacyStrips}
        onSelect={setSelected}
        onModeChange={changeMode}
        onRecord={() => requestConsent(mode)}
        onImport={importFile}
        onSettings={onSettings}
      />
      <main className="pane">{pane}</main>
      {consent && (
        <Confirm
          title={S.consentTitle}
          body={consentText(consent.info)}
          confirmLabel={S.consentConfirm}
          focusCancel
          onConfirm={() => startRecording(consent)}
          onCancel={() => setConsent(null)}
        />
      )}
      {settings && !settings.retention_notice_answered && (
        <RetentionNotice retention={settings.retention} onAnswered={onSettingsChange} onError={fail} />
      )}
      {toast && <Toast message={toast} onClose={() => setToast(null)} />}
    </div>
  );
}

function upsert(list: Meta[], meta: Meta): Meta[] {
  return [meta, ...list.filter((m) => m.id !== meta.id)].sort(newestFirst);
}

const newestFirst = (a: Meta, b: Meta) => Number(b.id) - Number(a.id);
