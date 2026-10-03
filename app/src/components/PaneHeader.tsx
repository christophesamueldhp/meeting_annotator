import type { Meta } from "../api";
import { formatDateTime, formatDuration } from "../format";
import { S } from "../strings";

/** Title and meta row of a meeting; `extra` adds items such as the speaker count. */
export function PaneHeader({ meta, extra = [] }: { meta: Meta; extra?: string[] }) {
  const details = [formatDateTime(meta.created_at)];
  if (meta.duration_s > 0) details.push(formatDuration(meta.duration_s));
  if (meta.original_name) details.push(meta.original_name);
  if (meta.system_audio_file !== null) details.push(S.online);
  details.push(...extra);
  return (
    <div className="pane-title">
      <h1>{meta.title}</h1>
      <p className="meta-row">
        {details.map((d, i) => (
          <span key={i}>{d}</span>
        ))}
      </p>
    </div>
  );
}
