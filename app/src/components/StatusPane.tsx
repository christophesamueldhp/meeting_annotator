import { useState, type ReactNode } from "react";
import type { Meta } from "../api";
import { formatLongDate } from "../format";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { Icon } from "./Icon";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

interface Props {
  meta: Meta;
  transcriptError?: string;
  onTranscribe: (numSpeakers: number | null) => void;
  onDelete: () => Promise<void>;
  children?: ReactNode;
}

export function StatusPane({ meta, transcriptError, onTranscribe, onDelete, children }: Props) {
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
        <h2 className="section-title"><Icon name={isError ? "alert" : "lanes"} size={19} />{title}</h2>
        {body && <p className={isError ? "error-text" : "muted"}>{body}</p>}
        {meta.audio_deleted_at !== null && <p className="muted">{S.audioDeleted(formatLongDate(meta.audio_deleted_at))}</p>}
        <div className="actions-row">
          <SpeakersSelect value={speakers} onChange={setSpeakers} online={meta.online} />
          <button className="btn btn-primary" onClick={() => onTranscribe(speakers)} disabled={!meta.can_transcribe}>
            {S.transcribe}
          </button>
          <button className="btn btn-secondary" onClick={() => setConfirmDelete(true)}>
            {S.delete}
          </button>
        </div>
      </div>
      {children}
      {confirmDelete && (
        <Confirm
          title={S.confirmDeleteTitle}
          body={S.confirmDeleteBody}
          confirmLabel={S.delete}
          danger
          onConfirm={async () => {
            try { await onDelete(); }
            finally { setConfirmDelete(false); }
          }}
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
