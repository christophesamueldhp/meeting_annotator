import { memo, useEffect, useEffectEvent, useMemo, useRef, useState, useSyncExternalStore, type RefObject } from "react";
import { events, type AnnotationTag, type DraftLine, type LiveMarker, type MeetingAnnotations, type Meta, type Track } from "../api";
import { formatClock, formatTimestamp } from "../format";
import { activitySpans, addSample, litBars } from "../lib/activity";
import { ANNOTATION_TAGS, addLiveMarker, appendScratchpadTimestamp, removeLiveMarker, setScratchpad, type AnnotationStore } from "../lib/annotations";
import type { CarryOverSources } from "../lib/carryOver";
import { isEditingTarget } from "../lib/playback";
import { activeElapsed, type RecordingClock } from "../lib/recordingClock";
import { speakerColor } from "../lib/timeline";
import { S } from "../strings";
import { useEvent } from "../useEvent";
import { Icon } from "./Icon";
import { BrandMark } from "./BrandMark";
import { parseRecordingCommand } from "../lib/recordingCommand";
import { PaneHeader } from "./PaneHeader";
import { BoundScratchpad } from "./Scratchpad";
import { SpeakersSelect } from "./SpeakersSelect";
import { TagEditor } from "./TagEditor";

const EMPTY_MARKERS: LiveMarker[] = [];

interface LevelHub {
  get: (track: Track) => number;
  subscribe: (track: Track, listener: () => void) => () => void;
  push: (track: Track, rms: number) => void;
  reset: () => void;
}

function createLevelHub(): LevelHub {
  const values: Record<Track, number> = { mic: 0, system: 0 };
  const listeners: Record<Track, Set<() => void>> = { mic: new Set(), system: new Set() };
  return {
    get: (track) => values[track],
    subscribe(track, listener) {
      listeners[track].add(listener);
      return () => { listeners[track].delete(listener); };
    },
    push(track, rms) {
      const lit = litBars(rms);
      if (values[track] === lit) return;
      values[track] = lit;
      for (const listener of listeners[track]) listener();
    },
    reset() {
      for (const track of ["mic", "system"] as const) {
        if (values[track] === 0) continue;
        values[track] = 0;
        for (const listener of listeners[track]) listener();
      }
    },
  };
}

interface Props {
  meeting: Meta;
  tagSuggestions: readonly string[];
  onTagsChange: (tags: string[]) => Promise<void>;
  carryOver: CarryOverSources;
  visible: boolean;
  annotationStore: AnnotationStore;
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
  micSilent: boolean;
  onOpenMicSettings: () => void;
  onOpenSystemSettings: () => void;
}

/** A silent system track can't be told apart from a denied one, so only hint after a while. */
const NO_SYSTEM_AUDIO_HINT_S = 5;
const MAX_DRAFT_LINES = 500;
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
  track,
  levels,
  active,
}: {
  name: string;
  device: string;
  color: string;
  buckets: number[];
  elapsed: number;
  track: Track;
  levels: LevelHub;
  active: boolean;
}) {
  return (
    <div className="activity-lane">
      <span className="activity-label">
        <strong>{name}</strong>
        <span title={device}>{device}</span>
      </span>
      <div className="activity-track" aria-hidden="true">
        <ActivitySpans buckets={buckets} elapsed={elapsed} color={color} />
      </div>
      <LiveMeter track={track} levels={levels} active={active} />
    </div>
  );
});

const ActivitySpans = memo(function ActivitySpans({ buckets, elapsed, color }: {
  buckets: number[];
  elapsed: number;
  color: string;
}) {
  return activitySpans(buckets, elapsed).map((span, i) => (
    <span key={i} style={{ left: `${span.left}%`, width: `${span.width}%`, background: color }} />
  ));
});

function useElapsed(clock: RecordingClock, visible: boolean) {
  const [elapsed, setElapsed] = useState(() => Math.floor(activeElapsed(clock)));
  useEffect(() => {
    if (!visible) return;
    const sample = () => setElapsed(Math.floor(activeElapsed(clock)));
    sample();
    if (clock.kind === "running") {
      const timer = setInterval(sample, 250);
      return () => clearInterval(timer);
    }
  }, [clock, visible]);
  return clock.kind === "paused" ? activeElapsed(clock) : elapsed;
}

function ElapsedClock({ clock, visible, hud }: { clock: RecordingClock; visible: boolean; hud?: boolean }) {
  const elapsed = useElapsed(clock, visible);
  return <p className={hud ? "hud-clock mono" : "timer mono"} aria-label={S.elapsedTime}>{formatClock(elapsed)}</p>;
}

const LiveMeter = memo(function LiveMeter({ track, levels, active }: { track: Track; levels: LevelHub; active: boolean }) {
  const subscribe = useMemo(() => (listener: () => void) => levels.subscribe(track, listener), [levels, track]);
  const lit = useSyncExternalStore(subscribe, () => (active ? levels.get(track) : 0));
  return <LevelBars color={speakerColor(TRACK_COLOR[track])} lit={lit} />;
});

interface ActivitySamples {
  buckets: Record<Track, number[]>;
  micHeard: boolean;
  systemHeard: boolean;
}

interface RecordingTrack {
  track: Track;
  name: string;
  device: string;
}

function RecordingActivity({ samples, clock, visible, tracks, levels, micSilent, onOpenMicSettings, onOpenSystemSettings }: {
  samples: RefObject<ActivitySamples>;
  clock: RecordingClock;
  visible: boolean;
  tracks: RecordingTrack[];
  levels: LevelHub;
  micSilent: boolean;
  onOpenMicSettings: () => void;
  onOpenSystemSettings: () => void;
}) {
  const [activity, setActivity] = useState(() => ({ ...samples.current, elapsed: activeElapsed(clock) }));
  const elapsed = clock.kind === "paused" ? activeElapsed(clock) : activity.elapsed;
  const active = visible && clock.kind === "running";
  useEffect(() => {
    if (!visible) return;
    const sample = () => setActivity({ ...samples.current, elapsed: activeElapsed(clock) });
    sample();
    if (clock.kind === "running") {
      const timer = setInterval(sample, 1000);
      return () => clearInterval(timer);
    }
  }, [clock, samples, visible]);

  return (
    <>
      <section className="activity" aria-label={S.whoIsTalking}>
        {tracks.map(({ track, name, device }) => (
          <ActivityLane key={track} track={track} name={name} device={device} color={speakerColor(TRACK_COLOR[track])}
            buckets={activity.buckets[track]} elapsed={elapsed} levels={levels} active={active} />
        ))}
      </section>
      {micSilent && !activity.micHeard && (
        <p className="notice" role="status">
          {S.noMicAudioYet}{" "}
          <button className="link" onClick={onOpenMicSettings}>{S.openSettings}</button>
        </p>
      )}
      {tracks.length > 1 && !activity.systemHeard && elapsed > NO_SYSTEM_AUDIO_HINT_S && (
        <p className="notice">
          {S.noSystemAudioYet}{" "}
          <button className="link" onClick={onOpenSystemSettings}>{S.openSettings}</button>
        </p>
      )}
    </>
  );
}

interface NumberedDraftLine {
  id: number;
  line: DraftLine;
}

const DraftLines = memo(function DraftLines({ lines, online, visible }: { lines: NumberedDraftLine[]; online: boolean; visible: boolean }) {
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    if (list.current && visible) list.current.scrollTop = list.current.scrollHeight;
  }, [lines, visible]);
  return (
    <ul ref={list} className="draft-lines" aria-live="polite">
      {lines.map(({ id, line }) => (
        <li key={id} className="draft-line">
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
  annotationStore,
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
  micSilent,
  onOpenMicSettings,
  onOpenSystemSettings,
}: Props) {
  const { id: meetingId, title } = meeting;
  const subscribeAnnotations = useMemo(() => (listener: () => void) => annotationStore.subscribe(meetingId, listener),
    [annotationStore, meetingId]);
  const annotationsLoaded = useSyncExternalStore(subscribeAnnotations, () => annotationStore.get(meetingId) !== undefined);
  const liveMarkers = useSyncExternalStore(subscribeAnnotations, () => annotationStore.get(meetingId)?.liveMarkers ?? EMPTY_MARKERS);
  const [levels] = useState(createLevelHub);
  const online = systemDevice !== null;
  const paused = clock.kind === "paused";
  const samples = useRef<ActivitySamples>({ buckets: { mic: [], system: [] }, micHeard: false, systemHeard: false });
  const nextLineId = useRef(0);
  const [lines, setLines] = useState<NumberedDraftLine[]>([]);
  const [showDraft, setShowDraft] = useState(false);
  const [draftError, setDraftError] = useState<string | null>(null);
  const [tag, setTag] = useState<AnnotationTag>("key");
  const [label, setLabel] = useState("");
  const scratchpadInput = useRef<HTMLTextAreaElement>(null);
  const hudToggle = useRef<HTMLButtonElement>(null);
  const usedHud = useRef(false);
  const canAnnotate = annotationsLoaded && !stopping;
  const canTimestamp = canAnnotate && !togglingPause;

  function markMoment(markTag = miniHud ? tag : "key", text = miniHud ? label : "") {
    if (!canTimestamp) return;
    const time = activeElapsed(clock);
    onAnnotationsChange(meetingId, (data) => addLiveMarker(data, time, markTag, text));
    if (miniHud) setLabel("");
  }

  function commitCommand(input: HTMLTextAreaElement) {
    if (!canTimestamp || input.selectionStart !== input.selectionEnd) return false;
    const { value, selectionStart: end } = input;
    if (end < value.length && value[end] !== "\n") return false;
    const start = value.slice(0, end).lastIndexOf("\n") + 1;
    const command = parseRecordingCommand(value.slice(start, end));
    if (!command) return false;
    const time = activeElapsed(clock);
    const notes = value.slice(0, start) + value.slice(end);
    onAnnotationsChange(meetingId, (data) =>
      addLiveMarker(setScratchpad(data, notes), time, command.tag, command.label));
    requestAnimationFrame(() => input.setSelectionRange(start, start));
    return true;
  }

  function editMarker(id: string, change: { tag: AnnotationTag } | { label: string }) {
    onAnnotationsChange(meetingId, (data) => ({
      ...data,
      liveMarkers: data.liveMarkers.map((marker) => marker.id === id ? { ...marker, ...change } : marker),
    }));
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
      document.querySelector("dialog[open], .app[inert]")) return;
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
    if (paused) levels.reset();
  }, [paused, levels]);
  useEvent(events.recordingLevel, ({ track, rms }) => {
    if (paused) return;
    if (visible) levels.push(track, rms);
    const previous = samples.current;
    const buckets = addSample(previous.buckets[track], activeElapsed(clock), rms);
    const micHeard = previous.micHeard || (track === "mic" && rms > 0);
    const systemHeard = previous.systemHeard || (track === "system" && rms > 0);
    if (buckets !== previous.buckets[track] || micHeard !== previous.micHeard || systemHeard !== previous.systemHeard) {
      samples.current = {
        buckets: buckets === previous.buckets[track] ? previous.buckets : { ...previous.buckets, [track]: buckets },
        micHeard,
        systemHeard,
      };
    }
  });
  useEvent(events.liveDraft, (line) => {
    setDraftError(null);
    const entry = { id: nextLineId.current++, line };
    setLines((all) => all.length >= MAX_DRAFT_LINES ? [...all.slice(all.length - MAX_DRAFT_LINES + 1), entry] : [...all, entry]);
  });
  useEvent(events.liveDraftError, (error) => {
    const reason = error.trim().replace(/\s+/g, " ");
    setDraftError(reason.length > 160 ? reason.slice(0, 159) + "…" : reason);
  });

  const pauseLabel = paused ? S.resume : S.pause;
  const tracks: RecordingTrack[] = online
    ? [
        { track: "mic", name: S.owner, device },
        { track: "system", name: S.others, device: systemDevice },
      ]
    : [{ track: "mic", name: S.mic, device }];

  const status = stopping ? S.stopping : paused ? S.paused : S.recording;
  const draftAlert = draftError !== null && (
    <p role="alert" className="draft-caption error-text">
      {S.draftUnavailable}{draftError && ` ${draftError}`}
    </p>
  );
  const markCount = S.markCount(liveMarkers.length);

  const pauseButton = (
    <button type="button" className="btn btn-secondary compact"
      disabled={stopping || togglingPause} aria-label={paused ? S.resumeRecording : S.pauseRecording}
      aria-busy={togglingPause} onClick={onTogglePause}>
      <Icon name={paused ? "play" : "pause"} size={14} />{pauseLabel}
    </button>
  );
  const stopButton = (
    <button type="button" className="btn btn-danger compact"
      disabled={stopping} onClick={() => onStop(speakers)}>
      <span className="stop-mark" data-stopping={stopping || undefined}><Icon name="stop" size={14} /></span>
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
          <ElapsedClock clock={clock} visible={visible} hud />
          <div className="hud-meters">
            {tracks.map(({ track }) => {
              const name = track === "mic" ? S.microphoneLevel : S.systemAudioLevel;
              return (
                <span key={track} className="hud-meter" role="img" aria-label={name} title={name}>
                  <Icon name={track === "mic" ? "mic" : "audio"} size={12} />
                  <LiveMeter track={track} levels={levels} active={visible && !paused} />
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
            <span key={markCount} className="mark-total mono" role="status">{markCount}</span>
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
          {live && <button className="btn btn-secondary compact" aria-expanded={showDraft} onClick={() => setShowDraft(!showDraft)}>
            {showDraft ? S.hideLiveTranscript : S.liveTranscript}
            {!showDraft && lines.length > 0 && <span className="draft-count">{lines.length}</span>}
          </button>}
        </header>
        <TagEditor tags={meeting.tags} suggestions={tagSuggestions} onSave={onTagsChange} />
        <div className="recording-console">
          <div className="recording-head">
            <div className="recording-state">
              <BrandMark size={26} recording={!visible || paused || stopping ? "idle" : "listening"} />
              <span className="live-pill" data-paused={paused || stopping || undefined} role="status">{status}</span>
              <ElapsedClock clock={clock} visible={visible} />
            </div>
            <div className="recording-actions">
              <button ref={hudToggle} type="button" className="btn btn-secondary compact" disabled={stopping || changingHud}
                onClick={() => onMiniHud(true)}>
                <Icon name="miniHud" size={15} />{S.miniHud}
              </button>
              {pauseButton}
              {stopButton}
            </div>
          </div>
          <RecordingActivity samples={samples} clock={clock} visible={visible} tracks={tracks} levels={levels}
            micSilent={micSilent} onOpenMicSettings={onOpenMicSettings} onOpenSystemSettings={onOpenSystemSettings} />
          <p className="notice">{S.notice}</p>
          <details className="capture-details">
            <summary>Audio devices &amp; speakers</summary>
            {tracks.map(({ track, name, device }) => <p key={track}>{name} · {device}</p>)}
            <SpeakersSelect value={speakers} onChange={onSpeakersChange} online={online} />
          </details>
        </div>
        {live && !showDraft && draftAlert}
        <div className="recording-workbench" data-live={live && showDraft || undefined}>
          <BoundScratchpad store={annotationStore} meetingId={meetingId} meeting={meeting} carryOver={carryOver} disabled={!canAnnotate}
            live={{ inputRef: scratchpadInput, commitCommand, tools: (
              <>
                <span key={markCount} className="mark-total mono" role="status">{markCount}</span>
                <button className="btn btn-secondary compact" disabled={!canTimestamp} onClick={stampScratchpad}
                  title={S.addTimestamp}>+ Timestamp</button>
                <button className="btn btn-mark compact" disabled={!canTimestamp} onClick={() => markMoment()} aria-keyshortcuts="M">
                  <Icon name="flag" size={15} />Mark moment<kbd aria-hidden="true">M</kbd>
                </button>
              </>
            ), markers: (
              <div className="capture-marks">
                <div className="capture-options" role="group" aria-label={S.liveMarkers}>
                  {ANNOTATION_TAGS.filter((option) => option !== "key").map((option) => (
                    <button key={option} className="tag-option" disabled={!canTimestamp} onClick={() => markMoment(option)}>
                      + {S.annotationTags[option]}
                    </button>
                  ))}
                </div>
                <ul className="capture-list">
                  {liveMarkers.slice().reverse().map((marker) => (
                    <li key={marker.id}>
                      <span className="mono">{formatTimestamp(marker.time)}</span>
                      <select aria-label="Marker category" value={marker.tag} disabled={!canAnnotate}
                        onChange={(event) => {
                          const next = ANNOTATION_TAGS.find((option) => option === event.currentTarget.value);
                          if (next) editMarker(marker.id, { tag: next });
                        }}>
                        {ANNOTATION_TAGS.map((option) => <option key={option} value={option}>{S.annotationTags[option]}</option>)}
                      </select>
                      <input aria-label={S.markerLabel} placeholder={S.markerLabel} value={marker.label} disabled={!canAnnotate}
                        onChange={(event) => editMarker(marker.id, { label: event.currentTarget.value })} />
                      <button className="icon-btn small" aria-label={S.removeMark} title={S.removeMark} disabled={!canAnnotate}
                        onClick={() => onAnnotationsChange(meetingId, (data) => removeLiveMarker(data, marker.id))}>
                        <Icon name="close" size={14} />
                      </button>
                    </li>
                  ))}
                </ul>
              </div>
            ) }}
            onUpdate={(update) => onAnnotationsChange(meetingId, (data) => setScratchpad(data, update(data.scratchpad)))} />
          {live && showDraft && (
            <section className="draft" aria-label={S.liveDraft}>
              <h2 className="section-title">{S.liveDraft}</h2>
              {draftAlert || <p className="draft-caption">{S.draftCaption}</p>}
              {lines.length > 0 ? (
                <DraftLines lines={lines} online={online} visible={visible} />
              ) : draftError === null && (
                <p role="status" className="draft-caption">
                  {stopping ? S.stopping : paused ? S.recordingPaused : S.listeningForSpeech}
                </p>
              )}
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
