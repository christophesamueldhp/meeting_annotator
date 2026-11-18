import { useEffect, useId, useState, type ReactNode } from "react";
import { S } from "../strings";

interface Props {
  title: string;
  body: string;
  confirmLabel: string;
  danger?: boolean;
  /** Focus Cancel first, so a held Enter key cannot confirm. */
  focusCancel?: boolean;
  children?: ReactNode;
  onConfirm: () => void;
  onCancel: () => void;
}

/** In-app confirmation; the webview's confirm() dialog is not used. */
export function Confirm({ title, body, confirmLabel, danger, focusCancel = danger, children, onConfirm, onCancel }: Props) {
  const [busy, setBusy] = useState(false);
  const titleId = useId();

  // A container onKeyDown would miss Escape once a backdrop click moves focus to <body>.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onCancel();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [onCancel]);

  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-labelledby={titleId}>
      <div className="dialog">
        <h2 id={titleId} className="section-title">{title}</h2>
        <p className="muted">{body}</p>
        {children}
        <div className="dialog-actions">
          <button className="btn btn-secondary" onClick={onCancel} autoFocus={focusCancel}>
            {S.cancel}
          </button>
          <button
            className={danger ? "btn btn-danger" : "btn btn-primary"}
            onClick={() => {
              setBusy(true);
              onConfirm();
            }}
            autoFocus={!focusCancel}
            disabled={busy}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
