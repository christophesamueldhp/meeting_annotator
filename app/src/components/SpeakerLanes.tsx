import { useMemo, useState, type KeyboardEvent, type MouseEvent } from "react";
import type { Segment, Speaker } from "../api";
import { formatTimestamp } from "../format";
import { lanes, meetingLength, speakerColor, ticks } from "../lib/timeline";
import { S } from "../strings";
import { Icon } from "./Icon";
import { InlineInput } from "./InlineInput";

const SEEK_STEP_S = 5;

interface Props {
  speakers: Speaker[];
  segments: Segment[];
  duration: number;
  current: number;
  playing: boolean;
  onToggle: () => void;
  onSeek: (t: number) => void;
  onRename: (label: string, name: string) => void;
  /** Why there is no audio; shown in place of the position, with playback and seeking off. */
  unavailable?: string;
}

/** Play/pause, one lane per speaker over the meeting's time line, and the playhead. */
export function SpeakerLanes({ speakers, segments, duration, current, playing, onToggle, onSeek, onRename, unavailable }: Props) {
  const [editing, setEditing] = useState<string | null>(null);
  const total = meetingLength(segments, duration);
  const rows = useMemo(() => lanes(segments, speakers.map((s) => s.label), total), [segments, speakers, total]);
  const clamp = (t: number) => Math.min(total, Math.max(0, t));
  const position = total > 0 ? (100 * clamp(current)) / total : 0;

  function seekToPointer(e: MouseEvent<HTMLDivElement>) {
    const box = e.currentTarget.getBoundingClientRect();
    if (box.width <= 0) return;
    onSeek(clamp(((e.clientX - box.left) / box.width) * total));
  }

  function seekByKey(e: KeyboardEvent<HTMLDivElement>) {
    if (e.metaKey || e.altKey || e.ctrlKey) return;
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
      <div className="player-bar">
        <button
          className="play-btn"
          aria-label={playing ? S.pause : S.play}
          onClick={onToggle}
          disabled={unavailable !== undefined}
        >
          <Icon name={playing ? "pause" : "play"} size={14} />
        </button>
        {unavailable !== undefined ? (
          <span className="muted">{unavailable}</span>
        ) : (
          <span>
            <strong>{formatTimestamp(current)}</strong>
            <span className="muted">{S.ofTotal(formatTimestamp(total))}</span>
          </span>
        )}
      </div>
      <div className="lanes">
        <div className="lane-names">
          {speakers.map((speaker, i) =>
            editing === speaker.label ? (
              <InlineInput
                key={speaker.label}
                initial={speaker.name}
                className="lane-input"
                onDone={(name) => {
                  setEditing(null);
                  if (name !== speaker.name) onRename(speaker.label, name);
                }}
              />
            ) : (
              <button key={speaker.label} className="lane-name" title={S.renameSpeaker} onClick={() => setEditing(speaker.label)}>
                <strong>{speaker.name}</strong>
                <span className="share">{rows[i].share}%</span>
              </button>
            ),
          )}
        </div>
        <div
          className="lane-tracks"
          role="slider"
          tabIndex={unavailable !== undefined ? -1 : 0}
          aria-disabled={unavailable !== undefined}
          aria-label={S.playbackPosition}
          aria-valuemin={0}
          aria-valuemax={Math.round(total)}
          aria-valuenow={Math.round(clamp(current))}
          aria-valuetext={S.timeOf(formatTimestamp(clamp(current)), formatTimestamp(total))}
          onClick={unavailable !== undefined ? undefined : seekToPointer}
          onKeyDown={unavailable !== undefined ? undefined : seekByKey}
        >
          {rows.map((lane) => (
            <div key={lane.label} className="lane-track">
              {lane.spans.map((s, j) => (
                <span key={j} style={{ left: `${s.left}%`, width: `${s.width}%`, background: speakerColor(lane.index) }} />
              ))}
            </div>
          ))}
          <span className="playhead" style={{ left: `${position}%` }} />
        </div>
      </div>
      <div className="ticks" aria-hidden="true">
        {ticks(total).map((t) => (
          <span key={t} style={{ left: `${(100 * t) / total}%` }}>
            {formatTimestamp(t)}
          </span>
        ))}
      </div>
    </section>
  );
}
