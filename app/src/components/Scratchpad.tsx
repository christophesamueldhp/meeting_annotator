import { useEffect, useRef } from "react";
import { S } from "../strings";
import { Icon } from "./Icon";

export function Scratchpad({ value, onChange, disabled, reveal }: {
  value: string;
  onChange: (value: string) => void;
  disabled?: boolean;
  reveal?: number;
}) {
  const card = useRef<HTMLDetailsElement>(null);
  const summary = useRef<HTMLElement>(null);
  useEffect(() => {
    if (reveal === undefined || !card.current) return;
    card.current.open = true;
    card.current.scrollIntoView({ block: "nearest" });
    summary.current?.focus({ preventScroll: true });
  }, [reveal]);

  return (
    <details className="scratchpad-card" ref={card}>
      <summary ref={summary}><Icon name="edit" size={15} />{S.scratchpad}<Icon name="down" size={14} /></summary>
      <textarea className="scratchpad-input" aria-label={S.scratchpad} placeholder={S.scratchpadPlaceholder}
        rows={4} value={value} disabled={disabled} onChange={(event) => onChange(event.currentTarget.value)} />
    </details>
  );
}
