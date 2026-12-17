import { useEffect, useState } from "react";
import { api, errorText, events, type DownloadProgress, type MissingModel } from "../api";
import { formatMegabytes } from "../format";
import { S } from "../strings";
import { useEvent } from "../useEvent";
import { BrandMark } from "./BrandMark";

export function SetupScreen({ missing, onDone, onSettings, onBusyChange, embedded = false }: {
  missing: MissingModel[];
  onDone: () => void;
  onSettings?: () => void;
  onBusyChange?: (busy: boolean) => void;
  embedded?: boolean;
}) {
  const [progress, setProgress] = useState<Record<string, DownloadProgress>>({});
  const [busy, setBusy] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    onBusyChange?.(busy);
    return () => onBusyChange?.(false);
  }, [busy, onBusyChange]);
  useEvent(events.setupProgress, (p) => setProgress((all) => ({ ...all, [p.key]: p })));
  useEvent(events.setupDone, () => {
    setBusy(false);
    setCancelling(false);
    onDone();
  });
  useEvent(events.setupError, (message) => {
    setBusy(false);
    setCancelling(false);
    setError(message);
  });
  useEvent(events.setupCancelled, () => {
    setBusy(false);
    setCancelling(false);
  });

  function start() {
    setBusy(true);
    setError(null);
    api.downloadModels().catch((e) => {
      setBusy(false);
      setError(errorText(e));
    });
  }

  function cancel() {
    setCancelling(true);
    api.cancelDownload().catch((e) => {
      setCancelling(false);
      setError(errorText(e));
    });
  }

  return (
    <div className={embedded ? "settings-setup" : "setup"}>
      {embedded ? (
        <h3 className="status-line"><BrandMark size={22} active={busy} />{S.setupTitle}</h3>
      ) : (
        <>
          <span className="empty-symbol"><BrandMark size={32} active={busy} /></span>
          <h1>{S.setupTitle}</h1>
        </>
      )}
      {!embedded && <p className="lead">{S.setupBody}</p>}
      <ul className="downloads">
        {missing.map((m) => {
          const p = progress[m.key];
          return (
            <li key={m.key}>
              <div className="download-row">
                <span>{m.label}</span>
                <span className="muted">{describe(p)}</span>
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
        {busy ? S.downloading : error ? S.retry : S.download}
      </button>
      {busy && (
        <button className="btn btn-secondary" disabled={cancelling} onClick={cancel}>
          {cancelling ? S.cancelling : S.cancel}
        </button>
      )}
      {onSettings && !busy && <button className="btn btn-secondary" onClick={onSettings}>{S.settings}</button>}
      <p className="hint">{S.setupHint}</p>
    </div>
  );
}

function describe(p: DownloadProgress | undefined): string {
  if (!p) return S.waiting;
  if (p.total !== null && p.done >= p.total) return S.done;
  return S.megabytes(formatMegabytes(p.done), p.total === null ? null : formatMegabytes(p.total));
}
