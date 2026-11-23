import { useEffect } from "react";
import { S } from "../strings";

export function Toast({ message, onClose }: { message: string; onClose: () => void }) {
  useEffect(() => {
    const timer = setTimeout(onClose, 6000);
    return () => clearTimeout(timer);
  }, [message]);
  return (
    <div className="toast" role="status">
      <span>{message}</span>
      <button className="toast-dismiss" onClick={onClose}>
        {S.dismiss}
      </button>
    </div>
  );
}
