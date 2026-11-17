import { memo, useEffect, useRef, useState } from "react";
import { events, type DraftLine, type Meta, type Track } from "../api";
import { formatClock } from "../format";
import { activitySpans, addSample, litBars } from "../lib/activity";
import { speakerColor } from "../lib/timeline";
import { S } from "../strings";
import { useEvent } from "../useEvent";
import { Icon } from "./Icon";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

interface Props {
  title: string;
  device: string;
  systemDevice: string | null;
  live: boolean;
  startedAt: number;
  speakers: number | null;
  onSpeakersChange: (n: number | null) => void;
  onStop: (numSpeakers: number | null) => void;
  /** A stop is in flight; finishing the audio files can take a while after a long meeting. */
  stopping: boolean;
  onOpenSystemSettings: () => void;
}

/** A silent system track can't be told apart from a denied one, so only hint after a while. */
const NO_SYSTEM_AUDIO_HINT_MS = 5000;
const BAR_HEIGHTS = [6, 9, 12, 15, 18];
/** Colour index per track: the owner's mic first, the others second. */
const TRACK_COLOR: Record<Track, number> = { mic: 0, system: 1 };

const ActivityLane = memo(function ActivityLane({
  name,
  device,
  color,
  buckets,
  elapsed,
  lit,
}: {
  name: string;
  device: string;
  color: string;
  buckets: number[];
  elapsed: number;
  lit: number;
}) {
  return (
    <div className="activity-lane">
      <span className="activity-label">
        <strong>{name}</strong>
        <span>{device}</span>
      </span>
      <div className="activity-track" aria-hidden="true">
        {activitySpans(buckets, elapsed).map((s, i) => (
          <span key={i} style={{ left: `${s.left}%`, width: `${s.width}%`, background: color }} />
        ))}
      </div>
      <span className="bars" aria-hidden="true">
        {BAR_HEIGHTS.map((h, i) => (
          <span key={h} style={{ height: h, background: i < lit ? color : undefined }} />
        ))}
      </span>
    </div>
  );
});

const DraftLines = memo(function DraftLines({ lines, online }: { lines: DraftLine[]; online: boolean }) {
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    if (list.current) list.current.scrollTop = list.current.scrollHeight;
  }, [lines]);
  return (
    <ul ref={list} className="draft-lines" aria-live="polite">
      {lines.map((line, i) => (
        <li key={i} className="draft-line">
          {online && (
            <span className="speaker-line">
              <span className="dot" style={{ background: speakerColor(TRACK_COLOR[line.track]) }} aria-hidden="true" />
              <strong>{line.track === "mic" ? S.owner : S.others}</strong>
            </span>
          )}
          <p>{line.text}</p>
        </li>
      ))}
    </ul>
  );
});

export function RecordingPane({
  title,
  device,
  systemDevice,
  live,
  startedAt,
  speakers,
  onSpeakersChange,
  onStop,
  stopping,
  onOpenSystemSettings,
}: Props) {
  const online = systemDevice !== null;
  const [now, setNow] = useState(() => Date.now());
  const [levels, setLevels] = useState<Record<Track, number>>({ mic: 0, system: 0 });
  const [buckets, setBuckets] = useState<Record<Track, number[]>>({ mic: [], system: [] });
  const [lines, setLines] = useState<DraftLine[]>([]);
  const [draftFailing, setDraftFailing] = useState(false);
  const [systemHeard, setSystemHeard] = useState(false);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(timer);
  }, []);
  useEvent(events.recordingLevel, ({ track, rms }) => {
    if (track === "system" && rms > 0) setSystemHeard(true); // a tap switched off in Settings sends exact zeros
    setLevels((l) => ({ ...l, [track]: rms }));
    setBuckets((b) => ({ ...b, [track]: addSample(b[track], (Date.now() - startedAt) / 1000, rms) }));
  });
  useEvent(events.liveDraft, (line) => {
    setDraftFailing(false);
    setLines((all) => [...all, line]);
  });
  useEvent(events.liveDraftError, () => setDraftFailing(true));

  const elapsed = (now - startedAt) / 1000;
  const tracks: { track: Track; name: string; device: string }[] = online
    ? [
        { track: "mic", name: S.owner, device },
        { track: "system", name: S.others, device: systemDevice },
      ]
    : [{ track: "mic", name: S.mic, device }];

  return (
    <div className="recording">
      <div className="recording-inner">
        <div className="recording-head">
          <div>
            <p className="recording-title">
              <span className="rec-dot" aria-hidden="true" />
              {title}
            </p>
            <p className="timer">{formatClock(elapsed)}</p>
          </div>
          <div className="recording-controls">
            <SpeakersSelect value={speakers} onChange={onSpeakersChange} online={online} stacked />
            <button className="btn btn-primary btn-large" disabled={stopping} onClick={() => onStop(speakers)}>
              <span className="stop-mark">
                <Icon name="stop" size={14} />
              </span>
              {stopping ? S.stopping : S.stop}
            </button>
          </div>
        </div>

        <section className="activity" aria-label={S.whoIsTalking}>
          {tracks.map((t) => (
            <ActivityLane
              key={t.track}
              name={t.name}
              device={t.device}
              color={speakerColor(TRACK_COLOR[t.track])}
              buckets={buckets[t.track]}
              elapsed={elapsed}
              lit={litBars(levels[t.track])}
            />
          ))}
        </section>

        {online && !systemHeard && now - startedAt > NO_SYSTEM_AUDIO_HINT_MS && (
          <p className="notice">
            {S.noSystemAudioYet}{" "}
            <button className="link" onClick={onOpenSystemSettings}>
              {S.openSettings}
            </button>
          </p>
        )}
        <p className="notice">{S.notice}</p>

        {live && (
          <section className="draft">
            <p className={draftFailing ? "draft-caption error-text" : "draft-caption"}>
              {draftFailing ? S.draftUnavailable : S.draftCaption}
            </p>
            <DraftLines lines={lines} online={online} />
          </section>
        )}
      </div>
    </div>
  );
}

/** A meeting stuck showing `recording` that isn't this session's active recording, e.g. after a webview reload. */
export function RecordingElsewhere({ meta, stopping, onStop }: { meta: Meta; stopping: boolean; onStop: () => void }) {
  return (
    <div className="pane-body">
      <PaneHeader meta={meta} />
      <div className="status">
        <p className="muted">{S.recordingElsewhere}</p>
        <div className="actions-row">
          <button className="btn btn-primary" disabled={stopping} onClick={onStop}>
            <span className="stop-mark">
              <Icon name="stop" size={14} />
            </span>
            {stopping ? S.stopping : S.stop}
          </button>
        </div>
      </div>
    </div>
  );
}

export function MicBlocked({ onOpen, onDismiss }: { onOpen: () => void; onDismiss: () => void }) {
  return (
    <div className="pane-body">
      <div className="status">
        <h2 className="section-title">{S.micBlockedTitle}</h2>
        <p className="muted">{S.micBlockedBody}</p>
        <div className="actions-row">
          <button className="btn btn-primary" onClick={onOpen}>
            {S.openSettings}
          </button>
          <button className="btn btn-secondary" onClick={onDismiss}>
            {S.dismiss}
          </button>
        </div>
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
    <div className="pane-body">
      <div className="status">
        <h2 className="section-title">{S.systemBlockedTitle}</h2>
        <p className="muted">{S.systemBlockedBody}</p>
        <div className="actions-row">
          <button className="btn btn-primary" onClick={onOpen}>
            {S.openSettings}
          </button>
          <button className="btn btn-secondary" onClick={onMicOnly}>
            {S.micOnly}
          </button>
          <button className="btn btn-secondary" onClick={onDismiss}>
            {S.dismiss}
          </button>
        </div>
      </div>
    </div>
  );
}
