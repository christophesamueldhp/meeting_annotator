import { useCallback, useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  api,
  errorText,
  events,
  MIC_SILENT,
  PERMISSION_DENIED,
  SYSTEM_PERMISSION_DENIED,
  type JobProgress,
  type Meta,
  type MissingModel,
  type RecordingMode,
  type Retention,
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
import { choosePane } from "./lib/pane";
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
  const [setupError, setSetupError] = useState<string | null>(null);
  const check = useCallback(() => {
    api.setupStatus().then(setMissing).catch((e) => setSetupError(errorText(e)));
  }, []);
  useEffect(check, [check]);
  if (setupError) return <p className="empty error-text">{setupError}</p>;
  if (missing === null) return null;
  return missing.length > 0 ? <SetupScreen missing={missing} onDone={check} /> : <Main />;
}

interface Recording {
  id: string;
  device: string;
  systemDevice: string | null;
  live: boolean;
  startedAt: number;
  speakers: number | null;
}

function Main() {
  const [meetings, setMeetings] = useState<Meta[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [recording, setRecording] = useState<Recording | null>(null);
  const [stopping, setStopping] = useState(false);
  const [progress, setProgress] = useState<Record<string, JobProgress>>({});
  const [toast, setToast] = useState<string | null>(null);
  const [micBlocked, setMicBlocked] = useState(false);
  const [systemBlocked, setSystemBlocked] = useState(false);
  const [mode, setMode] = useState<RecordingMode>(loadMode);
  /** The mode of a recording that waits for the user's confirmation. */
  const [confirmRecord, setConfirmRecord] = useState<RecordingMode | null>(null);
  const [strips, setStrips] = useState<Record<string, Strip>>({});
  const [settings, setSettings] = useState<Settings | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  function changeMode(next: RecordingMode) {
    setMode(next);
    try {
      localStorage.setItem(MODE_KEY, next);
    } catch {
      // storage unavailable; the choice lasts for this session only
    }
  }
  /** Shows the matching permission pane; false for other errors. */
  function blocked(message: string): boolean {
    if (message === PERMISSION_DENIED) setMicBlocked(true);
    else if (message === SYSTEM_PERMISSION_DENIED) setSystemBlocked(true);
    else return false;
    return true;
  }
  const fail = (e: unknown) => setToast(errorText(e));
  // Strips change when a transcript is (re)made or a segment moves to another speaker.
  const stripRequest = useRef(0);
  const loadStrips = () => {
    // An earlier, slower request must not overwrite a newer answer.
    const request = ++stripRequest.current;
    api
      .meetingStrips()
      .then((s) => request === stripRequest.current && setStrips(s))
      .catch(fail);
  };

  useEffect(() => {
    api.listMeetings().then(setMeetings).catch(fail);
    api.getSettings().then(setSettings).catch(fail);
    loadStrips();
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  useEvent(events.meetingUpdated, (meta) => {
    setMeetings((list) => upsert(list, meta));
    if (meta.status === "queued") {
      setProgress(({ [meta.id]: _stale, ...rest }) => rest);
    }
    if (meta.status === "ready") loadStrips();
  });
  useEvent(events.jobProgress, (p) => setProgress((all) => ({ ...all, [p.id]: p })));
  useEvent(events.recordingError, (message) => {
    if (message === MIC_SILENT) {
      setToast(S.micSilent);
      return;
    }
    if (!blocked(message)) setToast(message);
    void stopRecording(recording?.speakers ?? null);
  });

  /** Runs once the user confirmed the participants were told. */
  async function startRecording(recordMode: RecordingMode) {
    setConfirmRecord(null);
    setMicBlocked(false);
    setSystemBlocked(false);
    try {
      const started = await api.startRecording(meetingTitle(new Date()), recordMode);
      setRecording({
        id: started.meta.id,
        device: started.device,
        systemDevice: started.system_device,
        live: started.live,
        startedAt: Date.now(),
        speakers: null,
      });
      setSelected(started.meta.id);
    } catch (e) {
      if (!blocked(errorText(e))) fail(e);
    }
  }

  async function stopRecording(numSpeakers: number | null) {
    // The Stop buttons and the recording-error handler all end here; one stop at a time.
    if (stopping) return;
    setStopping(true);
    // Clear only after the backend confirms, so the pane doesn't flash to StatusPane
    // in between (meta.status is still "recording" until this resolves).
    try {
      const meta = await api.stopRecording(numSpeakers);
      // null: the backend deleted a recording that held nothing (e.g. a blocked microphone)
      if (meta === null) setMeetings(await api.listMeetings());
      if (recording?.systemDevice && meta && !meta.online) {
        setToast(S.systemAudioMissing);
      }
    } catch (e) {
      fail(e);
    }
    setRecording(null);
    setStopping(false);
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
      setStrips(({ [id]: _gone, ...rest }) => rest);
      setSelected(null);
    } catch (e) {
      fail(e);
    }
  }

  async function saveRetention(retention: Retention) {
    try {
      setSettings(await api.setRetention(retention));
    } catch (e) {
      fail(e);
    }
    setSettingsOpen(false);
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
          onMicOnly={() => setConfirmRecord("in-person")}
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
          onSpeakersChange={(n) => setRecording((r) => r && { ...r, speakers: n })}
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
          onSegmentsChanged={loadStrips}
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
        mode={mode}
        progress={progress}
        strips={strips}
        onSelect={setSelected}
        onModeChange={changeMode}
        onRecord={() => setConfirmRecord(mode)}
        onImport={importFile}
        onSettings={() => setSettingsOpen(true)}
      />
      <main className="pane">{pane}</main>
      {settingsOpen && settings && (
        <SettingsDialog retention={settings.retention} onSave={saveRetention} onCancel={() => setSettingsOpen(false)} />
      )}
      {settings && !settings.retention_notice_answered && (
        <RetentionNotice retention={settings.retention} onAnswered={setSettings} onError={fail} />
      )}
      {confirmRecord && (
        <Confirm
          title={S.confirmRecordTitle}
          body={S.confirmRecordBody}
          confirmLabel={S.confirmRecordLabel}
          focusCancel
          onConfirm={() => startRecording(confirmRecord)}
          onCancel={() => setConfirmRecord(null)}
        />
      )}
      {toast && <Toast message={toast} onClose={() => setToast(null)} />}
    </div>
  );
}

/** Replaces or adds a meeting, keeping newest first (ids are creation times). */
function upsert(list: Meta[], meta: Meta): Meta[] {
  return [meta, ...list.filter((m) => m.id !== meta.id)].sort((a, b) => Number(b.id) - Number(a.id));
}
