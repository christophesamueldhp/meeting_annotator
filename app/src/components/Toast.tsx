import { useEffect } from "react";
import { S } from "../strings";

export function Toast({ message, onClose }: { message: string; onClose: () => void }) {
  // Depends on the message only: the parent re-renders often (progress events).
  useEffect(() => {
    const timer = setTimeout(onClose, 6000);
    return () => clearTimeout(timer);
  }, [message]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <div className="toast" role="status">
      <span>{message}</span>
      <button className="toast-dismiss" onClick={onClose}>
        {S.dismiss}
      </button>
    </div>
  );
}
