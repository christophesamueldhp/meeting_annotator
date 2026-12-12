import { useEffect } from "react";
import { S } from "../strings";
import { Icon } from "./Icon";

export function Toast({ message, onClose }: { message: string; onClose: () => void }) {
  useEffect(() => {
    const timer = setTimeout(onClose, 6000);
    return () => clearTimeout(timer);
  }, [message]);
  return (
    <div className="toast" role="status">
      <span>{message}</span>
      <button className="toast-dismiss icon-btn small" aria-label={S.dismiss} title={S.dismiss} onClick={onClose}>
        <Icon name="close" size={14} />
      </button>
    </div>
  );
}
