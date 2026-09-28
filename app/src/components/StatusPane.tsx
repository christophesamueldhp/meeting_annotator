import { useState } from "react";
import type { Meta } from "../api";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

interface Props {
  meta: Meta;
  onTranscribe: (numSpeakers: number | null) => void;
  onDelete: () => void;
}

export function StatusPane({ meta, onTranscribe, onDelete }: Props) {
  const [speakers, setSpeakers] = useState<number | null>(meta.num_speakers);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const { title, body } = describe(meta);
  return (
    <div className="pane-body">
      <PaneHeader meta={meta} />
      <div className="status">
        <h3>{title}</h3>
        {body && <p className={meta.status === "failed" ? "error-text" : "muted"}>{body}</p>}
        <div className="row-actions">
          <SpeakersSelect value={speakers} onChange={setSpeakers} online={meta.system_audio_file !== null} />
          <button className="primary" onClick={() => onTranscribe(speakers)}>
            {S.transcribe}
          </button>
          <button className="secondary" onClick={() => setConfirmDelete(true)}>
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
