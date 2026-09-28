import type { JobProgress, Meta, RecordingMode } from "../api";
import { formatDate, formatDuration } from "../format";
import { S } from "../strings";

interface Props {
  meetings: Meta[];
  selected: string | null;
  recording: boolean;
  mode: RecordingMode;
  progress: Record<string, JobProgress>;
  onSelect: (id: string) => void;
  onModeChange: (mode: RecordingMode) => void;
  onRecord: () => void;
  onImport: () => void;
}

const MODES: { mode: RecordingMode; label: string }[] = [
  { mode: "in-person", label: S.inPerson },
  { mode: "online", label: S.online },
];

export function Sidebar({ meetings, selected, recording, mode, progress, onSelect, onModeChange, onRecord, onImport }: Props) {
  return (
    <aside className="sidebar">
      <button className="record" onClick={onRecord} disabled={recording}>
        {recording ? S.recording : S.record}
      </button>
      <div className="segmented" role="group" aria-label={S.recordingMode}>
        {MODES.map((m) => (
          <button
            key={m.mode}
            aria-pressed={mode === m.mode}
            className={mode === m.mode ? "on" : undefined}
            disabled={recording}
            onClick={() => onModeChange(m.mode)}
          >
            {m.label}
          </button>
        ))}
      </div>
      <button className="secondary" onClick={onImport}>
        {S.importFile}
      </button>
      <h2 className="label">{S.meetings}</h2>
      {meetings.length === 0 && <p className="muted">{S.noMeetings}</p>}
      <ul className="meetings">
        {meetings.map((m) => (
          <li key={m.id}>
            <button
              className={m.id === selected ? "meeting selected" : "meeting"}
              aria-current={m.id === selected ? "true" : undefined}
              onClick={() => onSelect(m.id)}
            >
              <span className="meeting-title">{m.title}</span>
              <span className="meeting-sub">
                {formatDate(m.created_at)}
                {m.duration_s > 0 && ` · ${formatDuration(m.duration_s)}`}
              </span>
              <Pill meta={m} progress={progress[m.id]} />
            </button>
          </li>
        ))}
      </ul>
    </aside>
  );
}

function Pill({ meta, progress }: { meta: Meta; progress: JobProgress | undefined }) {
  if (meta.status === "transcribing") {
    const text = progress && progress.total > 0 ? `${Math.floor((100 * progress.done) / progress.total)}%` : "…";
    return <span className="pill pill-transcribing">{text}</span>;
  }
  const text = S.pills[meta.status];
  return text ? <span className={`pill pill-${meta.status}`}>{text}</span> : null;
}
