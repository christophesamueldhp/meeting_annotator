import { useRef, useState } from "react";

/** Enter or blur saves, Escape restores; `onDone` fires once. */
export function InlineInput({ initial, className, onDone }: { initial: string; className: string; onDone: (value: string) => void }) {
  const [value, setValue] = useState(initial);
  const finished = useRef(false);
  const finish = (v: string) => {
    if (finished.current) return;
    finished.current = true;
    onDone(v);
  };
  return (
    <input
      className={className}
      autoFocus
      value={value}
      onChange={(e) => setValue(e.target.value)}
      onBlur={() => finish(value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") finish(value);
        if (e.key === "Escape") finish(initial);
      }}
    />
  );
}
