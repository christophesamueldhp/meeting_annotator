import { useEffect, useState } from "react";
import { api, type Retention, type Settings } from "../api";
import { S } from "../strings";
import { RETENTIONS } from "./SettingsDialog";

interface Props {
  retention: Retention;
  onAnswered: (settings: Settings) => void;
  onError: (e: unknown) => void;
}

/** Shown once, on the first launch with audio retention. It has no Cancel: nothing is deleted until it is answered. */
export function RetentionNotice({ retention, onAnswered, onError }: Props) {
  const [value, setValue] = useState(retention);
  const [counts, setCounts] = useState<Record<Retention, number> | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api.retentionNoticeCounts().then(setCounts).catch(onError);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  async function answer() {
    setBusy(true);
    try {
      onAnswered(await api.answerRetentionNotice(value));
    } catch (e) {
      onError(e);
      setBusy(false);
    }
  }

  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-labelledby="retention-notice-title">
      <div className="dialog">
        <h2 id="retention-notice-title" className="section-title">{S.retentionNoticeTitle}</h2>
        <p className="muted">{S.retentionNoticeBody}</p>
        <label className="stacked-label">
          {S.retentionLabel}
          <select value={value} onChange={(e) => setValue(e.target.value as Retention)} autoFocus>
            {RETENTIONS.map((r) => (
              <option key={r} value={r}>
                {S.retentions[r]}
              </option>
            ))}
          </select>
        </label>
        {counts && <p>{S.retentionNoticeCount(counts[value])}</p>}
        <div className="dialog-actions">
          <button className="btn btn-primary" onClick={answer} disabled={busy || !counts}>
            {S.retentionNoticeConfirm}
          </button>
        </div>
      </div>
    </div>
  );
}
