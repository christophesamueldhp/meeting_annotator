import { useState } from "react";
import { api, errorText, events, type DownloadProgress, type MissingModel } from "../api";
import { formatMegabytes } from "../format";
import { S } from "../strings";
import { useEvent } from "../useEvent";

export function SetupScreen({ missing, onDone }: { missing: MissingModel[]; onDone: () => void }) {
  const [progress, setProgress] = useState<Record<string, DownloadProgress>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEvent(events.setupProgress, (p) => setProgress((all) => ({ ...all, [p.key]: p })));
  useEvent(events.setupDone, () => onDone());
  useEvent(events.setupError, (message) => {
    setBusy(false);
    setError(message);
  });

  function start() {
    setBusy(true);
    setError(null);
    api.downloadModels().catch((e) => {
      setBusy(false);
      setError(errorText(e));
    });
  }

  return (
    <div className="setup">
      <h1>{S.setupTitle}</h1>
      <p className="lead">{S.setupBody}</p>
      <ul className="downloads">
        {missing.map((m) => {
          const p = progress[m.key];
          return (
            <li key={m.key}>
              <div className="download-row">
                <span>{m.label}</span>
                <span className="muted num">{describe(p)}</span>
              </div>
              <div
                className="track"
                role="progressbar"
                aria-label={m.label}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={p?.total ? Math.round((100 * p.done) / p.total) : undefined}
              >
                <div style={{ width: `${p?.total ? (100 * p.done) / p.total : 0}%` }} />
              </div>
            </li>
          );
        })}
      </ul>
      {error && <p className="error-text">{error}</p>}
      <button className="btn btn-primary" disabled={busy} onClick={start}>
        {error ? S.retry : S.download}
      </button>
      <p className="hint">{S.setupHint}</p>
    </div>
  );
}

function describe(p: DownloadProgress | undefined): string {
  if (!p) return S.waiting;
  if (p.total !== null && p.done >= p.total) return S.done;
  return S.megabytes(formatMegabytes(p.done), p.total === null ? null : formatMegabytes(p.total));
}
