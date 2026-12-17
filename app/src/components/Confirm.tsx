import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { S } from "../strings";
import { Icon } from "./Icon";

interface ModalProps {
  title: string;
  body?: string;
  wide?: boolean;
  children?: ReactNode;
  actions: ReactNode;
  onCancel: () => void;
}

export function Modal({ title, body, wide, children, actions, onCancel }: ModalProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const bodyId = useId();

  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    const previous = document.activeElement;
    if (!element.open) element.showModal();
    const initial = element.querySelector<HTMLElement>("[data-initial-focus]:not(:disabled)")
      ?? (wide ? element.querySelector<HTMLElement>(".dialog-content select:not(:disabled), .dialog-content input:not(:disabled), .dialog-content textarea:not(:disabled)") : null)
      ?? element;
    initial.focus({ preventScroll: true });
    return () => {
      element.close();
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus({ preventScroll: true });
    };
  }, []);

  return (
    <dialog ref={dialog} tabIndex={-1} className={wide ? "dialog dialog-wide" : "dialog"} aria-labelledby={titleId}
      aria-describedby={body ? bodyId : undefined} aria-modal="true"
      onCancel={(event) => { event.preventDefault(); onCancel(); }}>
      <div className="dialog-header">
        <h2 id={titleId} className="section-title">{title}</h2>
        <button type="button" className="icon-btn" aria-label={S.dismiss} onClick={onCancel}><Icon name="close" /></button>
      </div>
      <div className="dialog-content">
        {body && <p id={bodyId} className="dialog-body">{body}</p>}
        {children}
      </div>
      <div className="dialog-actions">{actions}</div>
    </dialog>
  );
}

interface Props {
  title: string;
  body?: string;
  confirmLabel: string;
  danger?: boolean;
  focusCancel?: boolean;
  confirmDisabled?: boolean;
  wide?: boolean;
  children?: ReactNode;
  onConfirm: () => void | Promise<void>;
  onCancel: () => void;
}

export function Confirm({ title, body, confirmLabel, danger, focusCancel = danger, confirmDisabled, wide, children, onConfirm, onCancel }: Props) {
  const [busy, setBusy] = useState(false);

  function cancel() {
    if (!busy) onCancel();
  }

  return (
    <Modal title={title} body={body} wide={wide} onCancel={cancel} actions={
      <>
        <button className="btn btn-secondary" onClick={cancel} disabled={busy} data-initial-focus={focusCancel || undefined}>
          {S.cancel}
        </button>
        <button className={danger ? "btn btn-danger" : "btn btn-primary"}
          data-initial-focus={!wide && !focusCancel || undefined}
          disabled={busy || confirmDisabled}
          onClick={async () => {
            setBusy(true);
            try {
              await onConfirm();
            } finally {
              setBusy(false);
            }
          }}>
          {confirmLabel}
        </button>
      </>
    }>
      {children}
    </Modal>
  );
}
