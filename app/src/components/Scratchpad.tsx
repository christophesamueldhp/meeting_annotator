import { useEffect, useId, useMemo, useRef, useState, type ReactNode, type Ref } from "react";
import type { Meta } from "../api";
import { appendCarryOverChecklist, buildCarryOverChecklist, type CarryOverSources } from "../lib/carryOver";
import { S } from "../strings";
import { Icon } from "./Icon";

export function Scratchpad({ value, onUpdate, disabled, reveal, live, meeting, carryOver }: {
  value: string;
  onUpdate: (update: (value: string) => string) => void;
  disabled?: boolean;
  reveal?: number;
  live?: { inputRef: Ref<HTMLTextAreaElement>; timestampButton: ReactNode };
  meeting: Pick<Meta, "id" | "tags">;
  carryOver: CarryOverSources;
}) {
  const [expanded, setExpanded] = useState(false);
  const [carryOpen, setCarryOpen] = useState(false);
  const [viewAll, setViewAll] = useState(false);
  const [excluded, setExcluded] = useState<ReadonlySet<string>>(() => new Set());
  const card = useRef<HTMLElement>(null);
  const summary = useRef<HTMLButtonElement>(null);
  const bodyId = useId();
  const carryId = useId();
  const label = live ? S.liveScratchpad : S.scratchpad;
  const open = Boolean(live) || expanded;
  const brief = useMemo(() => buildCarryOverChecklist(carryOver.openItems, {
    currentMeeting: meeting, meetingsById: carryOver.meetingsById, scratchpad: value, viewAll,
  }), [carryOver, meeting, value, viewAll]);
  const showCarry = carryOpen && brief.count > 0;
  const selected = brief.items.filter(({ line, inserted }) => !inserted && !excluded.has(line));

  useEffect(() => {
    if (reveal === undefined || !card.current) return;
    setExpanded(true);
    card.current.scrollIntoView({ block: "nearest" });
    summary.current?.focus({ preventScroll: true });
  }, [reveal]);

  return (
    <section className={live ? "live-scratchpad" : "scratchpad-card"} aria-label={label} ref={card}>
      <div className="scratchpad-header">
        {live ? <h2 className="section-title"><Icon name="edit" size={17} />{label}</h2> : (
          <button type="button" className="scratchpad-toggle" ref={summary} aria-expanded={open} aria-controls={bodyId}
            onClick={() => {
              setExpanded(!expanded);
              if (expanded) setCarryOpen(false);
            }}><Icon name="edit" size={15} />{label}<Icon name="down" size={14} /></button>
        )}
        <div className="scratchpad-tools">
          {brief.count > 0 && (
            <button type="button" className="btn btn-secondary compact" aria-expanded={showCarry} aria-controls={carryId}
              onClick={() => { setExpanded(true); setCarryOpen(!showCarry); }}>{S.carryOver(brief.count)}</button>
          )}
          {live?.timestampButton}
        </div>
      </div>
      <div className="scratchpad-body" id={bodyId} hidden={!open}>
        <div className="carry-over" id={carryId} hidden={!showCarry}>
          {showCarry && <>
            <div className="carry-over-tools">
              {brief.canSwitchScope ? (
                <div className="segmented">
                  <button type="button" aria-pressed={!brief.showingAll} onClick={() => setViewAll(false)}>{S.matchingActions(brief.matchingTags)}</button>
                  <button type="button" aria-pressed={brief.showingAll} onClick={() => setViewAll(true)}>{S.allOpenActions}</button>
                </div>
              ) : <p>{brief.showingAll ? S.allOpenActions : S.matchingActions(brief.matchingTags)}</p>}
            </div>
            <ul className="carry-over-items">
              {brief.items.map(({ line, task, context, inserted }) => (
                <li key={line}><label>
                  <input type="checkbox" checked={!inserted && !excluded.has(line)} disabled={disabled || inserted}
                    onChange={(event) => {
                      const checked = event.currentTarget.checked;
                      setExcluded((previous) => {
                        const next = new Set(previous);
                        if (checked) next.delete(line);
                        else next.add(line);
                        return next;
                      });
                    }} />
                  <span>{task}<small>{context}{inserted && ` · ${S.alreadyInScratchpad}`}</small></span>
                </label></li>
              ))}
            </ul>
            <button type="button" className="btn btn-secondary compact" disabled={disabled || selected.length === 0}
              onClick={() => onUpdate((current) => appendCarryOverChecklist(current, selected.map(({ line }) => line)))}>
              {S.insertCarryOver}
            </button>
          </>}
        </div>
        <textarea ref={live?.inputRef} className="scratchpad-input" aria-label={label} placeholder={S.scratchpadPlaceholder}
          rows={4} value={value} readOnly={disabled} onChange={(event) => {
            const next = event.currentTarget.value;
            onUpdate(() => next);
          }} />
      </div>
    </section>
  );
}
