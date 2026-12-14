import type { ReactNode } from "react";
import type { JobProgress, Meta } from "../api";
import { S } from "../strings";
import { BrandMark } from "./BrandMark";
import { Icon } from "./Icon";
import { PaneHeader } from "./PaneHeader";

interface Props {
  meta: Meta;
  progress: JobProgress | undefined;
  onCancel: () => void;
  children?: ReactNode;
}

const STAGES = [
  { id: "load", label: "Load", description: S.stages.load },
  { id: "decode", label: "Decode", description: S.stages.decode },
  { id: "vad", label: "VAD", description: S.stages.vad },
  { id: "diarize", label: "Diarize", description: S.stages.diarize },
  { id: "echo", label: "Echo", description: S.stages.echo },
  { id: "transcribe", label: "Transcribe", description: S.stages.transcribe },
];

export function ProgressPane({ meta, progress, onCancel, children }: Props) {
  const queued = meta.status === "queued";
  const stage = progress?.stage ?? "load";
  const position = queued ? -1 : STAGES.findIndex((item) => item.id === stage);
  const clips = !queued && progress && progress.total > 0 ? progress : null;
  const percent = clips ? Math.max(0, Math.min(100, (100 * clips.done) / clips.total)) : undefined;
  return (
    <div className="pane-body">
      <PaneHeader meta={meta} />
      <section className="progress" aria-label={S.transcriptionProgress}>
        <div className="progress-row">
          <h2 className="section-title"><BrandMark size={22} active={!queued} />{S.transcriptionProgress}</h2>
          {clips && <span className="mono muted">{S.clips(clips.done, clips.total)}</span>}
        </div>
        <ol className="stage-stepper">
          {STAGES.map(({ id, label }, index) => {
            const skipped = id === "echo" && !meta.online && index < position;
            const state = index === position ? "active" : index < position && !skipped ? "done" : "pending";
            return (
              <li key={id} data-state={state} aria-current={state === "active" ? "step" : undefined}
                aria-label={skipped ? `${label}, skipped` : state === "done" ? `${label}, complete` : label}>
                <span className="stage-indicator">{state === "done" ? <Icon name="check" size={14} /> : <span />}</span>
                {label}
              </li>
            );
          })}
        </ol>
        <p className="stage" role="status">{queued ? S.queued : STAGES[position]?.description ?? stage}</p>
        {percent !== undefined && (
          <div className="track" role="progressbar" aria-label={S.transcriptionProgress}
            aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(percent)}>
            <div style={{ width: `${percent}%` }} />
          </div>
        )}
        <div className="progress-footer">
          {!queued && <p className="muted">{S.keepWorking}</p>}
          <button className="btn btn-secondary" onClick={onCancel}>{S.cancel}</button>
        </div>
      </section>
      {children}
    </div>
  );
}
