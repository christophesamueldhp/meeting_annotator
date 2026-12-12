import { useMemo, useState, type KeyboardEvent, type MouseEvent } from "react";
import type { Segment, Speaker } from "../api";
import { formatTimestamp } from "../format";
import { PLAYBACK_RATES, playbackRate, type PlaybackRate } from "../lib/playback";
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
  rate: PlaybackRate;
  onToggle: () => void;
  onSeek: (t: number) => void;
  onRateChange: (rate: PlaybackRate) => void;
  onRename: (label: string, name: string) => void;
  unavailable?: string;
}

export function SpeakerLanes({ speakers, segments, duration, current, playing, rate, onToggle, onSeek, onRateChange, onRename, unavailable }: Props) {
  const [editing, setEditing] = useState<string | null>(null);
  const off = unavailable !== undefined;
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
          disabled={off}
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
        {!off && (
          <select aria-label={S.playbackSpeed} value={rate} onChange={(e) => {
            const next = playbackRate(Number(e.currentTarget.value));
            if (next !== undefined) onRateChange(next);
          }}>
            {PLAYBACK_RATES.map((value) => <option key={value} value={value}>{value}×</option>)}
          </select>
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
          tabIndex={off ? -1 : 0}
          aria-disabled={off}
          aria-label={S.playbackPosition}
          aria-valuemin={0}
          aria-valuemax={Math.round(total)}
          aria-valuenow={Math.round(clamp(current))}
          aria-valuetext={S.timeOf(formatTimestamp(clamp(current)), formatTimestamp(total))}
          onClick={off ? undefined : seekToPointer}
          onKeyDown={off ? undefined : seekByKey}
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
