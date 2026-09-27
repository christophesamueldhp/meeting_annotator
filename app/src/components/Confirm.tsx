import type { ReactNode } from "react";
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
  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-label={title}>
      <div className="dialog">
        <h3>{title}</h3>
        <p className="muted">{body}</p>
        {children}
        <div className="dialog-actions">
          <button className="secondary" onClick={onCancel}>
            {S.cancel}
          </button>
          <button className={danger ? "danger" : "primary"} onClick={onConfirm} autoFocus>
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
