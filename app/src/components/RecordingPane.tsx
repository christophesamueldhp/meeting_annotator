import { memo, useEffect, useEffectEvent, useRef, useState } from "react";
import { events, type AnnotationTag, type DraftLine, type MeetingAnnotations, type Meta, type Track } from "../api";
import { formatClock, formatTimestamp } from "../format";
import { activitySpans, addSample, litBars } from "../lib/activity";
import { ANNOTATION_TAGS, addLiveMarker, appendScratchpadTimestamp, removeLiveMarker, setScratchpad } from "../lib/annotations";
import type { CarryOverSources } from "../lib/carryOver";
import { isEditingTarget } from "../lib/playback";
import { activeElapsed, type RecordingClock } from "../lib/recordingClock";
import { speakerColor } from "../lib/timeline";
import { S } from "../strings";
import { useEvent } from "../useEvent";
import { Icon } from "./Icon";
import { MarkerList, TagPicker } from "./AnnotationControls";
import { PaneHeader } from "./PaneHeader";
import { Scratchpad } from "./Scratchpad";
import { SpeakersSelect } from "./SpeakersSelect";
import { TagEditor } from "./TagEditor";

interface Props {
  meeting: Meta;
  tagSuggestions: readonly string[];
  onTagsChange: (tags: string[]) => Promise<void>;
  carryOver: CarryOverSources;
  visible: boolean;
  annotations: MeetingAnnotations | undefined;
  onAnnotationsChange: (id: string, edit: (data: MeetingAnnotations) => MeetingAnnotations) => void;
  device: string;
  systemDevice: string | null;
  live: boolean;
  clock: RecordingClock;
  speakers: number | null;
  onSpeakersChange: (n: number | null) => void;
  onTogglePause: () => void;
  togglingPause: boolean;
  miniHud: boolean;
  changingHud: boolean;
  onMiniHud: (enabled: boolean) => void;
  onStop: (numSpeakers: number | null) => void;
  stopping: boolean;
  onOpenSystemSettings: () => void;
}

/** A silent system track can't be told apart from a denied one, so only hint after a while. */
const NO_SYSTEM_AUDIO_HINT_S = 5;
const BAR_HEIGHTS = [6, 9, 12, 15, 18];
const TRACK_COLOR: Record<Track, number> = { mic: 0, system: 1 };

function LevelBars({ color, lit }: { color: string; lit: number }) {
  return (
    <span className="bars" aria-hidden="true">
      {BAR_HEIGHTS.map((h, i) => (
        <span key={h} data-lit={i < lit || undefined} style={{ height: h, background: i < lit ? color : undefined }} />
      ))}
    </span>
  );
}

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
      <LevelBars color={color} lit={lit} />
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
  meeting,
  tagSuggestions,
  onTagsChange,
  carryOver,
  visible,
  annotations,
  onAnnotationsChange,
  device,
  systemDevice,
  live,
  clock,
  speakers,
  onSpeakersChange,
  onTogglePause,
  togglingPause,
  miniHud,
  changingHud,
  onMiniHud,
  onStop,
  stopping,
  onOpenSystemSettings,
}: Props) {
  const { id: meetingId, title } = meeting;
  const online = systemDevice !== null;
  const paused = clock.kind === "paused";
  const [now, setNow] = useState(() => performance.now());
  const [levels, setLevels] = useState<Partial<Record<Track, { clock: RecordingClock; rms: number }>>>({});
  const [buckets, setBuckets] = useState<Record<Track, number[]>>({ mic: [], system: [] });
  const [lines, setLines] = useState<DraftLine[]>([]);
  const [draftFailing, setDraftFailing] = useState(false);
  const [systemHeard, setSystemHeard] = useState(false);
  const [tag, setTag] = useState<AnnotationTag>("key");
  const [label, setLabel] = useState("");
  const scratchpadInput = useRef<HTMLTextAreaElement>(null);
  const hudToggle = useRef<HTMLButtonElement>(null);
  const usedHud = useRef(false);
  const canAnnotate = annotations !== undefined && !stopping;
  const canTimestamp = canAnnotate && !togglingPause;

  function markMoment(markTag = tag) {
    if (!canTimestamp) return;
    const time = activeElapsed(clock);
    onAnnotationsChange(meetingId, (data) => addLiveMarker(data, time, markTag, label));
    setLabel("");
  }

  function stampScratchpad() {
    if (!canTimestamp) return;
    const time = activeElapsed(clock);
    onAnnotationsChange(meetingId, (data) => appendScratchpadTimestamp(data, time));
    requestAnimationFrame(() => {
      const input = scratchpadInput.current;
      if (!input) return;
      input.focus();
      input.setSelectionRange(input.value.length, input.value.length);
      input.scrollTop = input.scrollHeight;
    });
  }

  const handleRecordingKey = useEffectEvent((event: KeyboardEvent) => {
    if (!visible || event.repeat || event.defaultPrevented || event.isComposing ||
      event.altKey || event.metaKey || event.ctrlKey || event.shiftKey || isEditingTarget(event.target) ||
      document.querySelector("dialog[open]")) return;
    if (event.key === "Escape" && miniHud) {
      event.preventDefault();
      onMiniHud(false);
    } else if (event.key.toLowerCase() === "m") {
      event.preventDefault();
      markMoment();
    }
  });

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => handleRecordingKey(event);
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
  useEffect(() => {
    if (miniHud || usedHud.current) hudToggle.current?.focus();
    usedHud.current = miniHud;
  }, [miniHud]);
  useEffect(() => {
    if (paused) return;
    const timer = setInterval(() => setNow(performance.now()), 250);
    return () => clearInterval(timer);
  }, [paused]);
  useEvent(events.recordingLevel, ({ track, rms }) => {
    if (paused) return;
    if (track === "system" && rms > 0) setSystemHeard(true);
    setLevels((l) => ({ ...l, [track]: { clock, rms } }));
    const elapsed = activeElapsed(clock);
    setBuckets((b) => ({ ...b, [track]: addSample(b[track], elapsed, rms) }));
  });
  useEvent(events.liveDraft, (line) => {
    setDraftFailing(false);
    setLines((all) => [...all, line]);
  });
  useEvent(events.liveDraftError, () => setDraftFailing(true));

  const elapsed = activeElapsed(clock, now);
  const pauseLabel = paused ? S.resume : S.pause;
  const tracks: { track: Track; name: string; device: string }[] = online
    ? [
        { track: "mic", name: S.owner, device },
        { track: "system", name: S.others, device: systemDevice },
      ]
    : [{ track: "mic", name: S.mic, device }];

  const status = paused ? S.paused : S.pills.recording;
  const markCount = S.markCount(annotations?.liveMarkers.length ?? 0);
  function trackBars(track: Track) {
    const level = levels[track];
    return litBars(!paused && level?.clock === clock ? level.rms : 0);
  }

  const pauseButton = (
    <button type="button" className={miniHud ? "btn btn-secondary compact" : "btn btn-secondary btn-large"}
      disabled={stopping || togglingPause} aria-label={paused ? S.resumeRecording : S.pauseRecording}
      onClick={onTogglePause}>
      <Icon name={paused ? "play" : "pause"} size={14} />{pauseLabel}
    </button>
  );
  const stopButton = (
    <button type="button" className={miniHud ? "btn btn-danger compact" : "btn btn-danger btn-large"}
      disabled={stopping} onClick={() => onStop(speakers)}>
      <span className="stop-mark"><Icon name="stop" size={14} /></span>
      {stopping ? S.stopping : S.stop}
    </button>
  );

  if (miniHud) {
    return (
      <section className="hud-recording" aria-label={S.miniHud}>
        <div className="hud-controls">
          <span className="hud-status live-pill" data-paused={paused || undefined} role="status" aria-label={status} title={status}>
            <span className="rec-dot" aria-hidden="true" />
          </span>
          <p className="hud-clock mono" aria-label={S.elapsedTime}>{formatClock(elapsed)}</p>
          <div className="hud-meters">
            {tracks.map(({ track }) => {
              const name = track === "mic" ? S.microphoneLevel : S.systemAudioLevel;
              return (
                <span key={track} className="hud-meter" role="img" aria-label={name} title={name}>
                  <Icon name={track === "mic" ? "mic" : "audio"} size={12} />
                  <LevelBars color={speakerColor(TRACK_COLOR[track])} lit={trackBars(track)} />
                </span>
              );
            })}
          </div>
          {pauseButton}
          {stopButton}
          <button ref={hudToggle} type="button" className="icon-btn hud-expand"
            aria-label={S.expandMiniHud} title={S.expandMiniHud} aria-keyshortcuts="Escape"
            disabled={stopping || changingHud} onClick={() => onMiniHud(false)}>
            <Icon name="expand" size={14} />
          </button>
        </div>
        <form className="hud-markers" onSubmit={(event) => { event.preventDefault(); markMoment(); }}>
          <div className="hud-tags">
            <div className="tag-picker" role="group" aria-label={S.liveMarkers}>
              {ANNOTATION_TAGS.map((markTag) => (
                <button key={markTag} className="tag-option" type="button" disabled={!canTimestamp}
                  onClick={() => { setTag(markTag); markMoment(markTag); }}>
                  {S.annotationTags[markTag]}
                </button>
              ))}
            </div>
            <span className="mark-total mono" role="status">{markCount}</span>
          </div>
          <div className="hud-marker-entry">
            <input aria-label={S.markerLabel} placeholder={S.markerLabel} value={label}
              onChange={(event) => setLabel(event.currentTarget.value)} />
            <button type="submit" className="btn btn-mark compact" disabled={!canTimestamp}
              aria-label={S.addMark} title={S.addMark} aria-keyshortcuts="M">
              <Icon name="flag" size={15} />
            </button>
          </div>
        </form>
      </section>
    );
  }

  return (
    <div className="recording">
      <div className="recording-inner">
        <header className="pane-header recording-header">
          <h1>{title}</h1>
          <span className="live-pill" data-paused={paused || undefined} role="status">
            <span className="rec-dot" aria-hidden="true" />{status}
          </span>
        </header>
        <TagEditor tags={meeting.tags} suggestions={tagSuggestions} onSave={onTagsChange} />
        <div className="recording-console">
          <div className="recording-head">
            <div>
              <span className="muted">{S.elapsedTime}</span>
              <p className="timer mono" aria-label={S.elapsedTime}>{formatClock(elapsed)}</p>
            </div>
            <div className="recording-controls">
              <SpeakersSelect value={speakers} onChange={onSpeakersChange} online={online} stacked />
              <div className="recording-actions">
                <button ref={hudToggle} type="button" className="btn btn-secondary btn-large" disabled={stopping || changingHud}
                  onClick={() => onMiniHud(true)}>
                  <Icon name="miniHud" size={15} />{S.miniHud}
                </button>
                {pauseButton}
                {stopButton}
              </div>
            </div>
          </div>

          <section className="activity" aria-label={S.whoIsTalking}>
            {tracks.map((t) => {
              return <ActivityLane
                key={t.track}
                name={t.name}
                device={t.device}
                color={speakerColor(TRACK_COLOR[t.track])}
                buckets={buckets[t.track]}
                elapsed={elapsed}
                lit={trackBars(t.track)}
              />;
            })}
          </section>

          {online && !systemHeard && elapsed > NO_SYSTEM_AUDIO_HINT_S && (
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
          <div className="capture-notes">
            <section className="moment-studio" aria-label={S.liveMarkers}>
              <div className="section-head">
                <h2 className="section-title"><Icon name="flag" size={17} />{S.liveMarkers}</h2>
                <span className="mark-total mono" role="status">{markCount}</span>
              </div>
              <form className="moment-form" onSubmit={(event) => { event.preventDefault(); markMoment(); }}>
                <TagPicker selected={tag} onSelect={setTag} />
                <div className="moment-entry">
                  <input aria-label={S.markerLabel} placeholder={S.markerLabel} value={label}
                    onChange={(event) => setLabel(event.currentTarget.value)} />
                  <button className="btn btn-mark" disabled={!canTimestamp} aria-keyshortcuts="M">
                    <Icon name="flag" size={15} />{S.addMark}<kbd aria-hidden="true">M</kbd>
                  </button>
                </div>
              </form>
              {annotations && annotations.liveMarkers.length > 0 && (
                <MarkerList markers={annotations.liveMarkers} onRemove={canAnnotate ? (id) => {
                  onAnnotationsChange(meetingId, (data) => removeLiveMarker(data, id));
                } : undefined} />
              )}
            </section>
            <Scratchpad meeting={meeting} carryOver={carryOver} value={annotations?.scratchpad ?? ""} disabled={!canAnnotate}
              live={{ inputRef: scratchpadInput, timestampButton: (
                <button type="button" className="btn btn-mark compact mono" onClick={stampScratchpad}
                  disabled={!canTimestamp} aria-label={S.addTimestamp} title={S.addTimestamp}>
                  + [{formatTimestamp(elapsed)}]
                </button>
              ) }}
              onUpdate={(update) => onAnnotationsChange(meetingId, (data) => setScratchpad(data, update(data.scratchpad)))} />
          </div>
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
