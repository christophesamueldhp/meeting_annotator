import type { Meta } from "../api";
import { formatDate, formatDuration } from "../format";

export function PaneHeader({ meta }: { meta: Meta }) {
  const details = [formatDate(meta.created_at)];
  if (meta.duration_s > 0) details.push(formatDuration(meta.duration_s));
  if (meta.original_name) details.push(meta.original_name);
  return (
    <div className="pane-header">
      <h1>{meta.title}</h1>
      <p className="muted">{details.join(" · ")}</p>
    </div>
  );
}
