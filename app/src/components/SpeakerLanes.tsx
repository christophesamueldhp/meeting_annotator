import { useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import type { Segment, Speaker } from "../api";
import { formatTimestamp } from "../format";
import type { AnnotationTime } from "../lib/annotations";
import { PLAYBACK_RATES, SEEK_STEP_S, type PlaybackRate } from "../lib/playback";
import { computeSpeakerAnalytics, detectSpeakerNameHints } from "../lib/speakerInsights";
import { lanes, MARK_SPACING_PX, markerRows, meetingLength, speakerColor, ticks } from "../lib/timeline";
import { S } from "../strings";
import { Icon } from "./Icon";
import { InlineInput } from "./InlineInput";

interface Props {
  speakers: Speaker[];
  segments: Segment[];
  duration: number;
  current: number;
  playing: boolean;
  rate: PlaybackRate;
  speakerFilter: string | null;
  autoFollow: boolean;
  marks: AnnotationTime[];
  markIndex: number;
  onJump: (mark: AnnotationTime) => void;
  onJumpToSegment: (index: number) => void;
  onToggle: () => void;
  onSeek: (t: number) => void;
  onRateChange: (rate: PlaybackRate) => void;
  onSpeakerFilter: (label: string) => void;
  onFollowChange: () => void;
  onRename: (label: string, name: string) => void;
  renamePending: boolean;
  playback: { kind: "audio" } | { kind: "deleted"; message: string } | { kind: "transcript" };
}

function markTitle(mark: AnnotationTime) {
  const about = mark.kind === "live" ? mark.label : mark.note;
  return [formatTimestamp(mark.time), S.annotationTags[mark.tag], about].filter(Boolean).join(" · ");
}

export function SpeakerLanes({
  speakers, segments, duration, current, playing, rate, speakerFilter, autoFollow, marks, markIndex,
  onJump, onJumpToSegment, onToggle, onSeek, onRateChange, onSpeakerFilter, onFollowChange, onRename, renamePending, playback,
}: Props) {
  const [editing, setEditing] = useState<string | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  const [trackWidth, setTrackWidth] = useState(0);
  const [showBreakdown, setShowBreakdown] = useState(false);
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(() => new Set());
  const breakdownId = useId();
  const suggestionsId = useId();
  const trackArea = useRef<HTMLDivElement>(null);
  const pointer = useRef<number | null>(null);
  const off = playback.kind !== "audio";
  const transcriptOnly = playback.kind === "transcript";
  const total = meetingLength(segments, duration);
  const rows = useMemo(() => lanes(segments, speakers.map((speaker) => speaker.label), total), [segments, speakers, total]);
  const analytics = useMemo(() => computeSpeakerAnalytics(speakers, segments), [speakers, segments]);
  const nameHints = useMemo(() => detectSpeakerNameHints(speakers, segments), [speakers, segments]);
  const visibleHints = nameHints.filter((hint) => !dismissed.has(hint.label));
  const clamp = (t: number) => Math.min(total, Math.max(0, t));
  const percent = (t: number) => total > 0 ? (100 * clamp(t)) / total : 0;
  const markPositions = marks.map((mark) => percent(mark.time));
  const { rows: markRows, count: markRowCount } = markerRows(markPositions.map((position) => position * trackWidth / 100));
  const markerHeight = total > 0 ? markRowCount * MARK_SPACING_PX : 0;
  const preview = hover === null ? undefined : segments.find((segment) => segment.start <= hover && segment.end >= hover);
  const hoveredSpeaker = preview && speakers.find((speaker) => speaker.label === preview.speaker);
  const ruler = total > 0 && total < 60 ? [0, total / 2, total] : ticks(total);
  const previousMark = markIndex >= 0
    ? marks[(markIndex - 1 + marks.length) % marks.length]
    : marks.findLast((mark) => mark.time < current) ?? marks.at(-1);
  const nextMark = markIndex >= 0
    ? marks[(markIndex + 1) % marks.length]
    : marks.find((mark) => mark.time >= current) ?? marks[0];

  useLayoutEffect(() => {
    const track = trackArea.current;
    if (!track) return;
    const measure = () => setTrackWidth(track.clientWidth);
    const observer = new ResizeObserver(measure);
    measure();
    observer.observe(track);
    return () => observer.disconnect();
  }, []);

  function pointerTime(e: PointerEvent<HTMLDivElement>) {
    const box = e.currentTarget.getBoundingClientRect();
    return box.width > 0 ? clamp(((e.clientX - box.left) / box.width) * total) : 0;
  }

  function seekByKey(e: KeyboardEvent<HTMLDivElement>) {
    if (off || e.metaKey || e.altKey || e.ctrlKey) return;
    const targets: Record<string, number> = {
      ArrowLeft: current - SEEK_STEP_S,
      ArrowRight: current + SEEK_STEP_S,
      Home: 0,
      End: total,
    };
    if (!Object.hasOwn(targets, e.key)) return;
    e.preventDefault();
    onSeek(clamp(targets[e.key]));
  }

  return (
    <section className="player" aria-label={S.whoSpoke}>
      <div className="timeline-heading">
        <h2 className="section-title"><Icon name="lanes" size={17} /> Speaker timeline</h2>
        <div className="timeline-tools">
          {marks.length > 0 && (
            <div className="mark-nav" role="group" aria-label="Jump between annotations">
              <Icon name="mark" size={14} />
              <span className="mark-nav-count mono">{S.markCount(marks.length)}</span>
              <button className="icon-btn small" aria-label={S.previousMark} title={S.previousMark} onClick={() => previousMark && onJump(previousMark)}><Icon name="left" size={14} /></button>
              <button className="icon-btn small" aria-label={S.nextMark} title={S.nextMark} onClick={() => nextMark && onJump(nextMark)}><Icon name="right" size={14} /></button>
            </div>
          )}
          <button type="button" className="btn btn-secondary compact" aria-expanded={showBreakdown}
            aria-controls={breakdownId} onClick={() => setShowBreakdown((open) => !open)}>
            {S.talkTime}<Icon name={showBreakdown ? "up" : "down"} size={13} />
          </button>
        </div>
      </div>
      {playback.kind === "transcript" ? (
        <p className="transcript-audio-status muted">{S.importedWithoutAudio}</p>
      ) : <div className="player-bar">
        <div className="transport">
          <button className="play-btn" aria-label={playing ? S.pause : S.play} onClick={onToggle} disabled={off}>
            <Icon name={playing ? "pause" : "play"} size={16} />
          </button>
          <button className="btn btn-quiet skip-btn" aria-label={S.playbackBack} title={S.playbackBack} disabled={off} onClick={() => onSeek(clamp(current - SEEK_STEP_S))}>
            <Icon name="back" size={14} /><span className="mono">−5s</span>
          </button>
          <button className="btn btn-quiet skip-btn" aria-label={S.playbackForward} title={S.playbackForward} disabled={off} onClick={() => onSeek(clamp(current + SEEK_STEP_S))}>
            <Icon name="forward" size={14} /><span className="mono">+5s</span>
          </button>
          {playback.kind === "deleted" ? <span className="muted">{playback.message}</span> : (
            <span className="transport-time mono">
              <strong>{formatTimestamp(current)}</strong> <span className="muted">/ {formatTimestamp(total)}</span>
            </span>
          )}
        </div>
        {!off && (
          <div className="transport-settings">
            <div className="segmented speed-control" role="group" aria-label={S.playbackSpeed}>
              {PLAYBACK_RATES.map((value) => (
                <button className="mono" key={value} aria-pressed={rate === value} onClick={() => onRateChange(value)}>{value}×</button>
              ))}
            </div>
            <button className="btn btn-secondary follow-btn" aria-pressed={autoFollow} onClick={onFollowChange}>
              <Icon name="follow" size={15} />{S.autoFollow}
            </button>
          </div>
        )}
      </div>}
      <div className="lanes">
        <div className="lane-names" style={markerHeight > 0 ? { paddingTop: markerHeight + 4 } : undefined}>
          {speakers.map((speaker, i) => (
            <div key={speaker.label} className="lane-name-row" data-selected={speakerFilter === speaker.label || undefined}>
              <span className="dot" style={{ background: speakerColor(i) }} aria-hidden="true" />
              {editing === speaker.label ? (
                <InlineInput initial={speaker.name} className="lane-input" label={S.renameSpeaker} onDone={(name) => {
                  setEditing(null);
                  if (name.trim() && name.trim() !== speaker.name) onRename(speaker.label, name.trim());
                }} />
              ) : (
                <button className="lane-name" aria-pressed={speakerFilter === speaker.label} title={speaker.name} onClick={() => onSpeakerFilter(speaker.label)}>
                  {speaker.name}
                </button>
              )}
              <span className="share mono">{rows[i].share}%</span>
              <button className="icon-btn small lane-edit" aria-label={S.renameSpeaker} title={S.renameSpeaker} onClick={() => setEditing(speaker.label)}>
                <Icon name="edit" size={13} />
              </button>
            </div>
          ))}
        </div>
        <div className="track-area" ref={trackArea}>
          {markerHeight > 0 && (
            <div className="timeline-marks" role="group" aria-label="Timeline annotations" style={{ height: markerHeight }}>
              {marks.map((mark, index) => (
                <button key={mark.kind === "live" ? mark.id : `segment-${mark.segmentIndex}`}
                  className={`timeline-mark ${mark.kind}`}
                  style={{ left: `${markPositions[index]}%`, top: (markRows[index] + 0.5) * MARK_SPACING_PX }}
                  aria-label={markTitle(mark)} title={markTitle(mark)} aria-current={index === markIndex ? "true" : undefined}
                  onClick={() => onJump(mark)}>
                  {mark.kind === "live" ? <Icon name="flag" size={12} /> : <span />}
                </button>
              ))}
            </div>
          )}
          <div className="track-lanes-wrap">
            <div
              className="lane-tracks"
              role={transcriptOnly ? undefined : "slider"}
              tabIndex={transcriptOnly ? undefined : off ? -1 : 0}
              aria-disabled={transcriptOnly ? undefined : off}
              aria-label={transcriptOnly ? undefined : S.playbackPosition}
              aria-valuemin={transcriptOnly ? undefined : 0}
              aria-valuemax={transcriptOnly ? undefined : Math.round(total)}
              aria-valuenow={transcriptOnly ? undefined : Math.round(clamp(current))}
              aria-valuetext={transcriptOnly ? undefined : S.timeOf(formatTimestamp(clamp(current)), formatTimestamp(total))}
              onPointerDown={(e) => {
                if (off || !e.isPrimary || e.button !== 0) return;
                const target = e.currentTarget;
                target.focus({ preventScroll: true });
                target.setPointerCapture(e.pointerId);
                pointer.current = e.pointerId;
                onSeek(pointerTime(e));
              }}
              onPointerMove={(e) => {
                const time = pointerTime(e);
                setHover(time);
                if (pointer.current === e.pointerId) onSeek(time);
              }}
              onPointerUp={(e) => {
                if (pointer.current !== e.pointerId) return;
                onSeek(pointerTime(e));
                if (e.pointerType !== "mouse") setHover(null);
              }}
              onLostPointerCapture={() => { pointer.current = null; }}
              onPointerLeave={() => setHover(null)}
              onKeyDown={seekByKey}
            >
              {rows.map((lane) => (
                <div key={lane.label} className="lane-track" data-dimmed={speakerFilter !== null && speakerFilter !== lane.label || undefined}>
                  {lane.spans.map((span, i) => (
                    <span key={i} style={{ left: `${span.left}%`, width: `${span.width}%`, background: speakerColor(lane.index) }} />
                  ))}
                </div>
              ))}
            </div>
            {total > 0 && marks.length > 0 && (
              <div className="timeline-guides" aria-hidden="true">
                {marks.map((mark) => (
                  <span
                    key={mark.kind === "live" ? `g-${mark.id}` : `g-seg-${mark.segmentIndex}`}
                    className={`timeline-guide ${mark.kind}`}
                    style={{ left: `${percent(mark.time)}%` }}
                  />
                ))}
              </div>
            )}
            {!off && total > 0 && <span className="playhead" style={{ left: `${percent(current)}%` }} aria-hidden="true" />}
            {hover !== null && total > 0 && (
              <div className="hover-guide" style={{ left: `${percent(hover)}%` }} aria-hidden="true">
                <div className="scrub-preview" data-end={percent(hover) > 68 || undefined} data-start={percent(hover) < 25 || undefined}>
                  <strong><span className="mono">{formatTimestamp(hover)}</span>{hoveredSpeaker && ` · ${hoveredSpeaker.name}`}</strong>
                  {preview && <span className="scrub-snippet">{preview.text}</span>}
                </div>
              </div>
            )}
          </div>
        </div>
        <div className="ticks mono" aria-hidden="true">
          {ruler.map((t) => <span key={t} style={{ left: `${percent(t)}%` }}>{formatTimestamp(t)}</span>)}
        </div>
      </div>
      {visibleHints.length > 0 && (
        <section className="name-hints" aria-labelledby={suggestionsId}>
          <div className="name-hints-heading">
            <h3 id={suggestionsId}>{S.nameSuggestions}</h3>
            <p className="muted">{S.nameSuggestionPrivacy}</p>
          </div>
          <ul>
            {visibleHints.map((hint) => {
              const time = formatTimestamp(hint.start);
              return (
                <li className="name-hint" key={hint.label}>
                  <div className="name-hint-evidence">
                    <strong>{hint.currentName} <Icon name="arrow" size={12} /> {hint.suggestedName}</strong>
                    <div>
                      <q>{hint.quote}</q>
                      <button type="button" className="link mono" aria-label={S.jumpToEvidence(time)}
                        onClick={() => onJumpToSegment(hint.segmentIndex)}>[{time}]</button>
                    </div>
                  </div>
                  <div className="name-hint-actions">
                    <button type="button" className="btn btn-secondary compact" disabled={renamePending}
                      onClick={() => onRename(hint.label, hint.suggestedName)}>{S.apply}</button>
                    <button type="button" className="btn btn-quiet compact"
                      onClick={() => setDismissed((previous) => new Set([...previous, hint.label]))}>{S.dismiss}</button>
                  </div>
                </li>
              );
            })}
          </ul>
        </section>
      )}
      <section className="talk-time" id={breakdownId} aria-labelledby={`${breakdownId}-heading`} hidden={!showBreakdown}>
        {showBreakdown && (
          <>
            <h3 id={`${breakdownId}-heading`}>{S.talkTimeBreakdown}</h3>
            {analytics.totalTalkSeconds > 0 ? (
              <div className="talk-time-bar" aria-hidden="true">
                {analytics.speakers.filter((speaker) => speaker.talkSeconds > 0).map((speaker) => (
                  <span key={speaker.label} style={{
                    width: `${100 * speaker.talkSeconds / analytics.totalTalkSeconds}%`,
                    background: speakerColor(speaker.index),
                  }} />
                ))}
              </div>
            ) : <p className="hint">{S.noSpokenTime}</p>}
            <table className="talk-time-table">
              <thead>
                <tr>
                  <th scope="col">{S.searchKinds.speaker}</th>
                  {S.talkTimeMetrics.map((metric) => <th key={metric} scope="col">{metric}</th>)}
                </tr>
              </thead>
              <tbody>
                {analytics.speakers.map((speaker) => (
                  <tr key={speaker.label} data-selected={speakerFilter === speaker.label || undefined}>
                    <th scope="row">
                      <button type="button" className="lane-name" title={speaker.name} aria-pressed={speakerFilter === speaker.label}
                        onClick={() => onSpeakerFilter(speaker.label)}>
                        <span className="dot" style={{ background: speakerColor(speaker.index) }} aria-hidden="true" />
                        <span>{speaker.name}</span>
                      </button>
                    </th>
                    <td className="mono">{speaker.sharePct}%</td>
                    <td className="mono">{formatTimestamp(speaker.talkSeconds)}</td>
                    <td className="mono">{speaker.turnCount}</td>
                    <td className="mono">{formatTimestamp(speaker.longestMonologueSeconds)}</td>
                    <td className="mono">{speaker.wordsPerMinute === null ? "—" : S.wordsPerMinute(speaker.wordsPerMinute)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </>
        )}
      </section>
    </section>
  );
}
