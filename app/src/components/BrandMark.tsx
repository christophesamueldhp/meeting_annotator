import { useState } from "react";
import { events } from "../api";
import { litBars } from "../lib/activity";
import { useEvent } from "../useEvent";

function ListeningWave() {
  const [levels, setLevels] = useState({ mic: 0, system: 0 });
  useEvent(events.recordingLevel, ({ track, rms }) => {
    const level = litBars(rms);
    setLevels((previous) => previous[track] === level ? previous : { ...previous, [track]: level });
  });
  const peak = Math.max(levels.mic, levels.system);
  return <Wave level={peak} />;
}

function Wave({ level }: { level?: number }) {
  return (
      <g className="brand-wave" style={level === undefined ? undefined : { transform: `scaleY(${0.42 + level * 0.13})` }}>
        <rect x="4" y="27" width="7" height="25" rx="3.5" />
        <rect x="15" y="10" width="7" height="34" rx="3.5" />
        <rect x="42" y="10" width="7" height="34" rx="3.5" />
        <rect x="53" y="27" width="7" height="25" rx="3.5" />
      </g>
  );
}

export function BrandMark({ size = 24, active = false, recording }: { size?: number; active?: boolean; recording?: "listening" | "idle" }) {
  return (
    <svg className="brand-mark" data-active={active || undefined} width={size} height={size}
      viewBox="0 0 64 64" aria-hidden="true" focusable="false">
      {recording === "listening" ? <ListeningWave /> : <Wave />}
      <path className="brand-bookmark" d="M29 21h6a3 3 0 0 1 3 3v27l-6-8-6 8V24a3 3 0 0 1 3-3Z" />
    </svg>
  );
}
