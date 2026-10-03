import type { JobProgress, Meta } from "../api";
import { S } from "../strings";
import { PaneHeader } from "./PaneHeader";

interface Props {
  meta: Meta;
  progress: JobProgress | undefined;
  onCancel: () => void;
}

export function ProgressPane({ meta, progress, onCancel }: Props) {
  const queued = meta.status === "queued";
  const clips = !queued && progress && progress.total > 0 ? progress : null;
  return (
    <div className="pane-body">
      <PaneHeader meta={meta} />
      <div className="progress">
        {queued ? (
          <p>{S.queued}</p>
        ) : (
          <div className="progress-row">
            <span className="stage">{S.stages[progress?.stage ?? "load"] ?? progress?.stage}</span>
            {clips && <span className="muted num">{S.clips(clips.done, clips.total)}</span>}
          </div>
        )}
        <div
          className={clips ? "track" : "track indeterminate"}
          role="progressbar"
          aria-label={S.transcriptionProgress}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={clips ? Math.round((100 * clips.done) / clips.total) : undefined}
        >
          <div style={clips ? { width: `${(100 * clips.done) / clips.total}%` } : undefined} />
        </div>
        {!queued && <p className="muted">{S.keepWorking}</p>}
        <button className="btn btn-secondary" onClick={onCancel}>
          {S.cancel}
        </button>
      </div>
    </div>
  );
}
