import { useEffect, useState } from "react";
import { api, errorText, type Retention, type Settings } from "../api";
import { S } from "../strings";
import { Modal } from "./Confirm";
import { RETENTIONS } from "./SettingsDialog";

interface Props {
  retention: Retention;
  onAnswered: (settings: Settings) => void;
}

export function RetentionNotice({ retention, onAnswered }: Props) {
  const [value, setValue] = useState(retention);
  const [counts, setCounts] = useState<Record<Retention, number> | null>(null);
  const [busy, setBusy] = useState(false);
  const [reviewing, setReviewing] = useState(true);

  const [countsError, setCountsError] = useState<string | null>(null);
  const [answerError, setAnswerError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let active = true;
    void api.retentionNoticeCounts().then(
      (next) => { if (active) setCounts(next); },
      (error) => { if (active) setCountsError(errorText(error)); },
    );
    return () => { active = false; };
  }, [attempt]);

  async function answer() {
    setBusy(true);
    setAnswerError(null);
    try {
      onAnswered(await api.answerRetentionNotice(value));
    } catch (e) {
      setAnswerError(errorText(e));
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
      {countsError !== null && (
        <div>
          <p className="error-text" role="alert">{S.retentionCountsFailed(countsError)}</p>
          <button className="btn btn-secondary" onClick={() => {
            setCountsError(null);
            setAttempt((previous) => previous + 1);
          }}>{S.retry}</button>
        </div>
      )}
      {answerError !== null && <p className="error-text" role="alert">{answerError}</p>}
    </Modal>
  );
}
