import { useEffect, useState } from "react";
import { events, type Meta } from "../api";
import { formatClock } from "../format";
import { S } from "../strings";
import { useEvent } from "../useEvent";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

interface Props {
  device: string;
  startedAt: number;
  speakers: number | null;
  onSpeakersChange: (n: number | null) => void;
  onStop: (numSpeakers: number | null) => void;
}

export function RecordingPane({ device, startedAt, speakers, onSpeakersChange, onStop }: Props) {
  const [now, setNow] = useState(Date.now());
  const [level, setLevel] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(timer);
  }, []);
  useEvent(events.recordingLevel, setLevel);
  return (
    <div className="center-pane">
      <div className="timer">{formatClock((now - startedAt) / 1000)}</div>
      <div className="meter" aria-hidden="true">
        {/* speech RMS is usually below 0.25, so scale it up for the meter */}
        <div style={{ width: `${Math.min(1, level * 4) * 100}%` }} />
      </div>
      <p className="muted">{device}</p>
      <SpeakersSelect value={speakers} onChange={onSpeakersChange} />
      <button className="record" onClick={() => onStop(speakers)}>
        {S.stop}
      </button>
      <p className="notice">{S.notice}</p>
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
