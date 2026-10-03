import { useEffect, useState, type ReactNode } from "react";
import { S } from "../strings";

interface Props {
  title: string;
  body: string;
  confirmLabel: string;
  danger?: boolean;
  children?: ReactNode;
  onConfirm: () => void;
  onCancel: () => void;
}

/** In-app confirmation; the webview's confirm() dialog is not used. */
export function Confirm({ title, body, confirmLabel, danger, children, onConfirm, onCancel }: Props) {
  const [busy, setBusy] = useState(false);

  // A container onKeyDown would miss Escape once a backdrop click moves focus to <body>.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onCancel();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [onCancel]);

  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-label={title}>
      <div className="dialog">
        <h2 className="section-title">{title}</h2>
        <p className="muted">{body}</p>
        {children}
        <div className="dialog-actions">
          <button className="btn btn-secondary" onClick={onCancel} autoFocus={danger}>
            {S.cancel}
          </button>
          <button
            className={danger ? "btn btn-danger" : "btn btn-primary"}
            onClick={() => {
              setBusy(true);
              onConfirm();
            }}
            autoFocus={!danger}
            disabled={busy}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
