import { memo, useEffect, useEffectEvent, useRef, useState } from "react";
import { events, type DraftLine, type Meta, type Track } from "../api";
import { formatClock, formatTimestamp } from "../format";
import { activitySpans, addSample, litBars } from "../lib/activity";
import { addLiveMarker, removeLiveMarker, type AnnotationTag, type MeetingAnnotations } from "../lib/annotations";
import { isEditingTarget } from "../lib/playback";
import { speakerColor } from "../lib/timeline";
import { S } from "../strings";
import { useEvent } from "../useEvent";
import { Icon } from "./Icon";
import { MarkerList, TagPicker } from "./AnnotationControls";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

interface Props {
  meetingId: string;
  visible: boolean;
  annotations: MeetingAnnotations;
  onAnnotationsChange: (id: string, edit: (data: MeetingAnnotations) => MeetingAnnotations) => void;
  title: string;
  device: string;
  systemDevice: string | null;
  live: boolean;
  startedAt: number;
  speakers: number | null;
  onSpeakersChange: (n: number | null) => void;
  onStop: (numSpeakers: number | null) => void;
  stopping: boolean;
  onOpenSystemSettings: () => void;
}

/** A silent system track can't be told apart from a denied one, so only hint after a while. */
const NO_SYSTEM_AUDIO_HINT_MS = 5000;
const BAR_HEIGHTS = [6, 9, 12, 15, 18];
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

const DraftLines = memo(function DraftLines({ lines, online, visible }: { lines: DraftLine[]; online: boolean; visible: boolean }) {
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    if (list.current && visible) list.current.scrollTop = list.current.scrollHeight;
  }, [lines, visible]);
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
          <span className="mono draft-time">{formatTimestamp(line.start)}</span>
        </li>
      ))}
    </ul>
  );
});

export function RecordingPane({
  meetingId,
  visible,
  annotations,
  onAnnotationsChange,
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
  const [tag, setTag] = useState<AnnotationTag>("key");
  const [label, setLabel] = useState("");

  function markMoment() {
    if (stopping) return;
    const time = Math.max(0, Math.floor((Date.now() - startedAt) / 1000));
    onAnnotationsChange(meetingId, (data) => addLiveMarker(data, time, tag, label));
    setLabel("");
  }

  const handleMarkKey = useEffectEvent((event: KeyboardEvent) => {
    if (!visible || event.key.toLowerCase() !== "m" || event.repeat || event.defaultPrevented || event.isComposing ||
      event.altKey || event.metaKey || event.ctrlKey || event.shiftKey || isEditingTarget(event.target) ||
      document.querySelector("dialog[open]")) return;
    event.preventDefault();
    markMoment();
  });

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => handleMarkKey(event);
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(timer);
  }, []);
  useEvent(events.recordingLevel, ({ track, rms }) => {
    if (track === "system" && rms > 0) setSystemHeard(true);
    setLevels((l) => ({ ...l, [track]: rms }));
    setBuckets((b) => ({ ...b, [track]: addSample(b[track], (Date.now() - startedAt) / 1000, rms) }));
  });
  useEvent(events.liveDraft, (line) => {
    setDraftFailing(false);
    setLines((all) => [...all, line]);
  });
  useEvent(events.liveDraftError, () => setDraftFailing(true));

  const elapsed = Math.max(0, (now - startedAt) / 1000);
  const tracks: { track: Track; name: string; device: string }[] = online
    ? [
        { track: "mic", name: S.owner, device },
        { track: "system", name: S.others, device: systemDevice },
      ]
    : [{ track: "mic", name: S.mic, device }];

  return (
    <div className="recording">
      <div className="recording-inner">
        <header className="pane-header recording-header">
          <h1>{title}</h1>
          <span className="live-pill"><span className="rec-dot" />{S.pills.recording}</span>
        </header>
        <div className="recording-console">
          <div className="recording-head">
            <div>
              <span className="muted">Elapsed time</span>
              <p className="timer mono" aria-label="Elapsed time">{formatClock(elapsed)}</p>
            </div>
            <div className="recording-controls">
              <SpeakersSelect value={speakers} onChange={onSpeakersChange} online={online} stacked />
              <button className="btn btn-danger btn-large" disabled={stopping} onClick={() => onStop(speakers)}>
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
        </div>

        <div className="recording-workbench" data-live={live || undefined}>
          <section className="moment-studio" aria-label={S.liveMarkers}>
            <div className="section-head">
              <h2 className="section-title"><Icon name="flag" size={17} />{S.liveMarkers}</h2>
              <span className="mark-total mono" role="status">{S.markCount(annotations.liveMarkers.length)}</span>
            </div>
            <form className="moment-form" onSubmit={(event) => { event.preventDefault(); markMoment(); }}>
              <TagPicker selected={tag} onSelect={setTag} />
              <div className="moment-entry">
                <input aria-label={S.markerLabel} placeholder={S.markerLabel} value={label}
                  onChange={(event) => setLabel(event.currentTarget.value)} />
                <button className="btn btn-mark" disabled={stopping} aria-keyshortcuts="M">
                  <Icon name="flag" size={15} />{S.addMark}<kbd aria-hidden="true">M</kbd>
                </button>
              </div>
            </form>
            {annotations.liveMarkers.length > 0 && <MarkerList markers={annotations.liveMarkers} onRemove={(id) => {
              onAnnotationsChange(meetingId, (data) => removeLiveMarker(data, id));
            }} />}
          </section>
          {live && (
            <section className="draft">
              <h2 className="section-title">Live draft</h2>
              <p className={draftFailing ? "draft-caption error-text" : "draft-caption"}>
                {draftFailing ? S.draftUnavailable : S.draftCaption}
              </p>
              <DraftLines lines={lines} online={online} visible={visible} />
            </section>
          )}
        </div>
      </div>
    </div>
  );
}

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
