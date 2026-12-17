import { useCallback, useEffect, useEffectEvent, useRef, useState } from "react";
import { S } from "../strings";
import { Icon } from "./Icon";

interface ToastMessage {
  message: string;
  revision: number;
}

export function useToast(): [ToastMessage | null, (message: string) => void, () => void] {
  const [toast, setToast] = useState<ToastMessage | null>(null);
  const revision = useRef(0);
  const show = useCallback((message: string) => {
    setToast({ message, revision: ++revision.current });
  }, []);
  const close = useCallback(() => setToast(null), []);
  return [toast, show, close];
}

export function Toast({ message, revision, onClose }: { message: string; revision?: number; onClose: () => void }) {
  const close = useEffectEvent(onClose);
  useEffect(() => {
    const timer = setTimeout(() => close(), 6000);
    return () => clearTimeout(timer);
  }, [message, revision]);
  return (
    <div className="toast" role="status">
      <span>{message}</span>
      <button className="toast-dismiss icon-btn small" aria-label={S.dismiss} title={S.dismiss} onClick={onClose}>
        <Icon name="close" size={14} />
      </button>
    </div>
  );
}
