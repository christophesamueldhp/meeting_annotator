import { useEffect, useState } from "react";
import { api, type Retention, type Settings } from "../api";
import { S } from "../strings";
import { Modal } from "./Confirm";
import { RETENTIONS } from "./SettingsDialog";

interface Props {
  retention: Retention;
  onAnswered: (settings: Settings) => void;
  onError: (e: unknown) => void;
}

export function RetentionNotice({ retention, onAnswered, onError }: Props) {
  const [value, setValue] = useState(retention);
  const [counts, setCounts] = useState<Record<Retention, number> | null>(null);
  const [busy, setBusy] = useState(false);
  const [reviewing, setReviewing] = useState(true);

  useEffect(() => {
    api.retentionNoticeCounts().then(setCounts).catch(onError);
  }, []);

  async function answer() {
    setBusy(true);
    try {
      onAnswered(await api.answerRetentionNotice(value));
    } catch (e) {
      onError(e);
      setBusy(false);
    }
  }

  if (!reviewing) {
    return (
      <section className="retention-review" aria-label={S.retentionNoticeTitle}>
        <h2 className="section-title">{S.retentionNoticeTitle}</h2>
        <button className="btn btn-primary" autoFocus onClick={() => setReviewing(true)}>Review audio retention</button>
      </section>
    );
  }

  return (
    <Modal title={S.retentionNoticeTitle} body={S.retentionNoticeBody}
      onCancel={() => { if (!busy) setReviewing(false); }}
      actions={<button className="btn btn-primary" onClick={answer} disabled={busy || !counts}>{S.retentionNoticeConfirm}</button>}>
      <label className="stacked-label">
        {S.retentionLabel}
        <select value={value} data-initial-focus onChange={(e) => {
          const retention = RETENTIONS.find((option) => option === e.currentTarget.value);
          if (retention) setValue(retention);
        }}>
          {RETENTIONS.map((r) => <option key={r} value={r}>{S.retentions[r]}</option>)}
        </select>
      </label>
      {counts && <p>{S.retentionNoticeCount(counts[value])}</p>}
    </Modal>
  );
}
