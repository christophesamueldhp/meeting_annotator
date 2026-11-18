import type { JobProgress, Meta, RecordingMode } from "../api";
import { formatDuration } from "../format";
import { groupMeetings, timeLabel } from "../lib/groups";
import { speakerColor, stripRuns, type Strip } from "../lib/timeline";
import { S } from "../strings";
import { Icon } from "./Icon";

interface Props {
  meetings: Meta[];
  selected: string | null;
  recording: boolean;
  mode: RecordingMode;
  progress: Record<string, JobProgress>;
  strips: Record<string, Strip>;
  onSelect: (id: string) => void;
  onModeChange: (mode: RecordingMode) => void;
  onRecord: () => void;
  onImport: () => void;
  onSettings: () => void;
}

const MODES: { mode: RecordingMode; label: string }[] = [
  { mode: "in-person", label: S.inPerson },
  { mode: "online", label: S.online },
];

export function Sidebar({ meetings, selected, recording, mode, progress, strips, onSelect, onModeChange, onRecord, onImport, onSettings }: Props) {
  const now = new Date();
  return (
    <aside className="sidebar">
      <div className="sidebar-actions">
        <button className="record-btn" onClick={onRecord} disabled={recording}>
          <Icon name="record" />
          {recording ? S.recording : S.record}
        </button>
        <div className="segmented" role="group" aria-label={S.recordingMode}>
          {MODES.map((m) => (
            <button key={m.mode} aria-pressed={mode === m.mode} disabled={recording} onClick={() => onModeChange(m.mode)}>
              {m.label}
            </button>
          ))}
        </div>
        <button className="import-btn" onClick={onImport}>
          <Icon name="import" />
          {S.importFile}
        </button>
      </div>
      <nav className="groups" aria-label={S.meetings}>
        {meetings.length === 0 && <p className="no-meetings">{S.noMeetings}</p>}
        {groupMeetings(meetings, now).map((group) => (
          <section key={group.label} className="group">
            <h2>{group.label}</h2>
            {group.items.map((m) => (
              <button
                key={m.id}
                className="meeting"
                aria-current={m.id === selected ? "true" : undefined}
                onClick={() => onSelect(m.id)}
              >
                <span className="meeting-title">{m.title}</span>
                <span className="meeting-sub">
                  <span className="meeting-time">{timeLabel(m.created_at, now)}</span>
                  <MeetingStrip meta={m} progress={progress[m.id]} strip={strips[m.id]} />
                  <StatusText meta={m} progress={progress[m.id]} />
                </span>
              </button>
            ))}
          </section>
        ))}
      </nav>
      <button className="import-btn settings-btn" onClick={onSettings}>
        <Icon name="settings" />
        {S.settings}
      </button>
    </aside>
  );
}

const percent = (p: JobProgress | undefined) => (p && p.total > 0 ? (100 * p.done) / p.total : null);

function MeetingStrip({ meta, progress, strip }: { meta: Meta; progress: JobProgress | undefined; strip: Strip | undefined }) {
  let parts: { width: number; color: string }[] = [];
  if (meta.status === "recording") parts = [{ width: 100, color: "var(--record-mark)" }];
  else if (meta.status === "transcribing") parts = [{ width: percent(progress) ?? 0, color: "var(--inverse)" }];
  else if (meta.status === "ready" && strip)
    parts = stripRuns(strip).map((r) => ({ width: r.width, color: r.index === null ? "transparent" : speakerColor(r.index) }));
  return (
    <span className="strip" aria-hidden="true">
      {parts.map((p, i) => (
        <span key={i} style={{ width: `${p.width}%`, background: p.color }} />
      ))}
    </span>
  );
}

function StatusText({ meta, progress }: { meta: Meta; progress: JobProgress | undefined }) {
  switch (meta.status) {
    case "ready":
      return <span className="meeting-status">{meta.duration_s > 0 ? formatDuration(meta.duration_s) : ""}</span>;
    case "transcribing": {
      const p = percent(progress);
      return <span className="meeting-status">{p === null ? "…" : `${Math.floor(p)}%`}</span>;
    }
    case "recording":
      return <span className="meeting-status live">{S.pills.recording}</span>;
    case "failed":
      return <span className="meeting-status alert">{S.pills.failed}</span>;
    default:
      return <span className="meeting-status">{S.pills[meta.status]}</span>;
  }
}
