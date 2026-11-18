import { useState } from "react";
import type { Meta } from "../api";
import { formatLongDate } from "../format";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

interface Props {
  meta: Meta;
  /** The stored transcript could not be read; shown instead of the status. */
  transcriptError?: string;
  onTranscribe: (numSpeakers: number | null) => void;
  onDelete: () => void;
}

export function StatusPane({ meta, transcriptError, onTranscribe, onDelete }: Props) {
  const [speakers, setSpeakers] = useState<number | null>(meta.num_speakers);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const { title, body } = transcriptError
    ? { title: S.transcriptUnreadableTitle, body: transcriptError }
    : describe(meta);
  const isError = transcriptError !== undefined || meta.status === "failed";
  return (
    <div className="pane-body">
      <PaneHeader meta={meta} />
      <div className="status">
        <h2 className="section-title">{title}</h2>
        {body && <p className={isError ? "error-text" : "muted"}>{body}</p>}
        {meta.audio_deleted_at !== null && <p className="muted">{S.audioDeleted(formatLongDate(meta.audio_deleted_at))}</p>}
        <div className="actions-row">
          <SpeakersSelect value={speakers} onChange={setSpeakers} online={meta.system_audio_file !== null} />
          <button className="btn btn-primary" onClick={() => onTranscribe(speakers)} disabled={meta.audio_deleted_at !== null}>
            {S.transcribe}
          </button>
          <button className="btn btn-secondary" onClick={() => setConfirmDelete(true)}>
            {S.delete}
          </button>
        </div>
      </div>
      {confirmDelete && (
        <Confirm
          title={S.confirmDeleteTitle}
          body={S.confirmDeleteBody}
          confirmLabel={S.delete}
          danger
          onConfirm={onDelete}
          onCancel={() => setConfirmDelete(false)}
        />
      )}
    </div>
  );
}

function describe(meta: Meta): { title: string; body: string | null } {
  switch (meta.status) {
    case "failed":
      return { title: S.failedTitle, body: meta.error };
    case "cancelled":
      return { title: S.cancelledTitle, body: S.cancelledBody };
    case "recovered":
      return { title: S.recoveredTitle, body: S.recoveredBody };
    default:
      return { title: meta.title, body: null };
  }
}
