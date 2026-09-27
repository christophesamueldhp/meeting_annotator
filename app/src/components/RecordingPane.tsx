import { useEffect, useRef, useState } from "react";
import { events, type DraftLine, type Meta, type Track } from "../api";
import { formatClock } from "../format";
import { S } from "../strings";
import { useEvent } from "../useEvent";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

interface Props {
  device: string;
  systemDevice: string | null;
  live: boolean;
  startedAt: number;
  speakers: number | null;
  onSpeakersChange: (n: number | null) => void;
  onStop: (numSpeakers: number | null) => void;
}

export function RecordingPane({ device, systemDevice, live, startedAt, speakers, onSpeakersChange, onStop }: Props) {
  const online = systemDevice !== null;
  const [now, setNow] = useState(Date.now());
  const [levels, setLevels] = useState<Record<Track, number>>({ mic: 0, system: 0 });
  const [lines, setLines] = useState<DraftLine[]>([]);
  const [draftFailing, setDraftFailing] = useState(false);
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(timer);
  }, []);
  useEffect(() => {
    if (list.current) list.current.scrollTop = list.current.scrollHeight;
  }, [lines]);
  useEvent(events.recordingLevel, ({ track, rms }) => setLevels((l) => ({ ...l, [track]: rms })));
  useEvent(events.liveDraft, (line) => {
    setDraftFailing(false);
    setLines((all) => [...all, line]);
  });
  useEvent(events.liveDraftError, () => setDraftFailing(true));
  return (
    <div className="center-pane">
      <div className="timer">{formatClock((now - startedAt) / 1000)}</div>
      <Meter label={online ? S.mic : null} level={levels.mic} device={device} />
      {systemDevice !== null && <Meter label={S.system} level={levels.system} device={systemDevice} />}
      <SpeakersSelect value={speakers} onChange={onSpeakersChange} online={online} />
      <button className="record" onClick={() => onStop(speakers)}>
        {S.stop}
      </button>
      <p className="notice">{S.notice}</p>
      {live && (
        <section className="draft">
          <p className={draftFailing ? "error-text" : "muted"}>{draftFailing ? S.draftUnavailable : S.draftCaption}</p>
          <ul ref={list} aria-live="polite">
            {lines.map((line, i) => (
              <li key={i}>
                {online && <span className="draft-speaker">{line.track === "mic" ? S.owner : S.others}</span>}
                {line.text}
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

function Meter({ label, level, device }: { label: string | null; level: number; device: string }) {
  return (
    <div className="meter-row">
      <div className="meter" aria-hidden="true">
        {/* speech RMS is usually below 0.25, so scale it up for the meter */}
        <div style={{ width: `${Math.min(1, level * 4) * 100}%` }} />
      </div>
      <p className="muted">{label ? `${label} · ${device}` : device}</p>
    </div>
  );
}

/** A meeting stuck showing `recording` that isn't this session's active recording, e.g. after a webview reload. */
export function RecordingElsewhere({ meta, onStop }: { meta: Meta; onStop: () => void }) {
  return (
    <div className="pane-body status">
      <PaneHeader meta={meta} />
      <p className="muted">{S.recordingElsewhere}</p>
      <button className="record" onClick={onStop}>
        {S.stop}
      </button>
    </div>
  );
}

export function MicBlocked({ onOpen, onDismiss }: { onOpen: () => void; onDismiss: () => void }) {
  return (
    <div className="pane-body status">
      <h3>{S.micBlockedTitle}</h3>
      <p className="muted">{S.micBlockedBody}</p>
      <div className="row-actions">
        <button className="primary" onClick={onOpen}>
          {S.openSettings}
        </button>
        <button className="secondary" onClick={onDismiss}>
          {S.dismiss}
        </button>
      </div>
    </div>
  );
}

export function SystemAudioBlocked({
  onOpen,
  onMicOnly,
  onDismiss,
}: {
  onOpen: () => void;
  onMicOnly: () => void;
  onDismiss: () => void;
}) {
  return (
    <div className="pane-body status">
      <h3>{S.systemBlockedTitle}</h3>
      <p className="muted">{S.systemBlockedBody}</p>
      <div className="row-actions">
        <button className="primary" onClick={onOpen}>
          {S.openSettings}
        </button>
        <button className="secondary" onClick={onMicOnly}>
          {S.micOnly}
        </button>
        <button className="secondary" onClick={onDismiss}>
          {S.dismiss}
        </button>
      </div>
    </div>
  );
}
