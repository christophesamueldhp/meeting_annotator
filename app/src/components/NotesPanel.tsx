import { memo, useEffect, useRef, useState } from "react";
import { api, errorText, type Settings, type Notes, type NotesLang, type NoteTemplate, type Segment, type Speaker, type StoredNotes } from "../api";
import { addNoteItem, editDecision, keyedActions, noteCitations, remapCollapsedTopics, type NotesEdit, type NotesEditOptions } from "../lib/noteItems";
import { notesSaves } from "../lib/saveQueue";
import { assigneeIndex, speakerColor, speakerInk } from "../lib/timeline";
import { isNoteTemplate, S } from "../strings";
import { BrandMark } from "./BrandMark";
import { Confirm } from "./Confirm";
import { Icon } from "./Icon";
import { InlineInput } from "./InlineInput";

interface Props {
  onSettings?: () => void;
  settings: Settings | null;
  onPersonal?: () => void;
  panelId: string;
  id: string;
  title: string;
  createdAt: number;
  segments: readonly Segment[];
  onJumpToSegment: (index: number) => void;
  onFlushAnnotations: () => Promise<void>;
  stored: StoredNotes | null;
  draft: Notes | null;
  saving: boolean;
  initialLang: NotesLang;
  completedActions: string[];
  onActionToggle: (key: string) => void;
  isActionToggleDisabled: (key: string) => boolean;
  onSave: (edit: NotesEdit, options?: NotesEditOptions) => void;
  speakers: Speaker[];
  busy: boolean;
  automaticError?: string | null;
  onClearAutomaticError?: () => void;
  transcriptEditing: boolean;
  onGenerating: (generating: boolean) => void;
  onError: (e: unknown) => void;
  onCopy: () => void;
  onChange: (stored: StoredNotes) => void;
}

export const NotesPanel = memo(function NotesPanel({
  onSettings, settings, onPersonal, panelId, id, segments, onJumpToSegment, onFlushAnnotations, stored, draft, saving, initialLang,
  completedActions, onActionToggle, isActionToggleDisabled, onSave, speakers, busy, automaticError, onClearAutomaticError, transcriptEditing, onGenerating, onError, onCopy, onChange,
}: Props) {
  const [missingProvider, setMissingProvider] = useState(false);
  const [destinationFailed, setDestinationFailed] = useState(false);
  const [generationFailed, setGenerationFailed] = useState(false);
  const [options, setOptions] = useState(false);
  const empty = !draft && !busy;
  const failed = destinationFailed || generationFailed || Boolean(automaticError);
  useEffect(() => {
    if (!empty && !options) return;
    let active = true;
    api.notesDestination().then((provider) => {
      if (!active) return;
      setMissingProvider(!provider);
      setDestinationFailed(false);
    }, () => {
      if (active) setDestinationFailed(true);
    });
    return () => { active = false; };
  }, [empty, options, settings]);
  const [selectedLang, setLang] = useState<NotesLang | null>(null);
  const [selectedTemplate, selectTemplate] = useState<NoteTemplate | null>(null);
  const lang = selectedLang ?? draft?.lang ?? initialLang;
  const template = selectedTemplate ?? draft?.template ?? "general";
  const [focusDraft, setFocusDraft] = useState<string | null>(null);
  const [focusOpen, setFocusOpen] = useState(false);
  const focusInput = useRef<HTMLInputElement>(null);
  const focusId = `${panelId}-focus`;
  const focus = focusDraft ?? stored?.focus ?? "";
  const canGenerate = !busy && !transcriptEditing && segments.length > 0;
  const [destination, setDestination] = useState<string | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const generation = useRef<{ cancelled: boolean; sent: boolean } | null>(null);

  useEffect(() => {
    if (!draft) return;
    setGenerationFailed(false);
    onClearAutomaticError?.();
  }, [draft, onClearAutomaticError]);

  useEffect(() => {
    if (!busy) setCancelling(false);
  }, [busy]);

  useEffect(() => {
    if (focusOpen) focusInput.current?.focus();
  }, [focusOpen]);

  async function generate() {
    if (!destination || busy || transcriptEditing || generation.current) return;
    const request = { cancelled: false, sent: false };
    generation.current = request;
    setDestination(null);
    setGenerationFailed(false);
    onClearAutomaticError?.();
    onGenerating(true);
    try {
      await notesSaves.settled(id);
      if (request.cancelled) return;
      await onFlushAnnotations();
      if (request.cancelled) return;
      request.sent = true;
      onChange(await api.generateNotes(id, lang, template, focus.trim() || null, draft ? "replace" : "create", destination));
      selectTemplate(null);
      setFocusDraft(null);
      setFocusOpen(false);
    } catch (e) {
      if (!request.cancelled && errorText(e) !== "cancelled") {
        setGenerationFailed(true);
        onError(e);
      }
    } finally {
      if (generation.current === request) {
        generation.current = null;
        onGenerating(false);
      }
    }
  }

  async function cancel() {
    setCancelling(true);
    const request = generation.current;
    if (request && !request.sent) {
      request.cancelled = true;
      generation.current = null;
      onGenerating(false);
      return;
    }
    try {
      await api.cancelNotes(id);
    } catch (e) {
      setCancelling(false);
      onError(e);
    }
  }

  async function regenerate() {
    try {
      const provider = await api.notesDestination();
      setMissingProvider(!provider);
      setDestinationFailed(false);
      if (!provider) {
        setOptions(true);
        return;
      }
      setDestination(provider);
    } catch (error) {
      setDestinationFailed(true);
      onError(error);
    }
  }

  return (
    <section className="notes" id={panelId} tabIndex={-1} aria-label={S.notes}>
      <div className="section-head">
        <div className="notes-heading">
          {empty && <div className="review-empty" role="status">
            <h2>{missingProvider ? "Set up meeting notes" : failed ? "Couldn’t generate notes" : "Create an overview"}</h2>
            <p>{missingProvider ? "No notes provider is configured. See Unified Notes in Settings for setup instructions."
              : failed ? "Check your provider and connection, then try again." : S.notesEmpty}</p>
            {onPersonal && <button className="link" onClick={onPersonal}>Write in My notes</button>}
          </div>}
          {draft && !busy && <div className="section-tools">
            <button className="btn btn-quiet compact" aria-expanded={options} onClick={() => setOptions(!options)}>Regenerate notes<Icon name="down" size={13} /></button>
            {!onPersonal && <button className="btn btn-secondary compact" onClick={onCopy}>{S.copyNotes}</button>}
          </div>}
        </div>
        {missingProvider && (empty || options) && !busy && onSettings ? <div>
          {draft && <p>See Unified Notes in Settings for provider setup instructions.</p>}
          <button className="btn btn-primary compact" onClick={onSettings}>Open Settings</button>
        </div> : (!draft || busy || options) && <>
          <div className="notes-generation">
            <select aria-label={S.notesLanguage} value={lang} disabled={busy} onChange={(e) => {
              const value = e.target.value;
              if (value === "id" || value === "en") setLang(value);
            }}>
              <option value="id">{S.notesLangs.id}</option>
              <option value="en">{S.notesLangs.en}</option>
            </select>
            <select aria-label={S.notesTemplate} value={template} disabled={busy} onChange={(e) => {
              const value = e.target.value;
              if (isNoteTemplate(value)) selectTemplate(value);
            }}>
              {Object.entries(S.noteTemplates).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
            </select>
            <button
              className="btn btn-secondary compact notes-focus-toggle"
              aria-expanded={focusOpen}
              aria-controls={focusId}
              data-active={focus.trim() !== ""}
              disabled={busy}
              onClick={() => setFocusOpen((open) => !open)}
            >
              {S.notesFocus}
            </button>
            {busy ? (
              <button className="btn btn-secondary compact" disabled={cancelling} onClick={cancel}>
                {cancelling ? S.cancelling : S.cancel}
              </button>
            ) : draft ? (
              <button
                className="btn btn-secondary compact"
                aria-label={S.regenerateNotesLabel}
                title={S.regenerateNotesLabel}
                disabled={!canGenerate}
                onClick={regenerate}
              >
                <Icon name="regenerate" size={14} />
                {S.regenerateNotes}
              </button>
            ) : (
              <button className="btn btn-primary compact" disabled={!canGenerate} onClick={regenerate}>
                {failed ? "Try again" : S.generateNotes}
              </button>
            )}
          </div>
          <div className="notes-focus-field" id={focusId} hidden={!focusOpen}>
            <input
              ref={focusInput}
              type="text"
              aria-label={S.notesFocusInput}
              placeholder={S.notesFocusPlaceholder}
              value={focus}
              maxLength={400}
              disabled={busy}
              onChange={(event) => setFocusDraft(event.target.value)}
            />
            <button
              className="icon-btn small"
              aria-label={S.clearNotesFocus}
              title={S.clearNotesFocus}
              disabled={busy || focus === ""}
              onClick={() => {
                setFocusDraft("");
                focusInput.current?.focus();
              }}
            >
              ×
            </button>
          </div>
          {!focusOpen && stored?.focus && (
            <button
              className="notes-focus-pill"
              title={S.savedNotesFocus(stored.focus)}
              aria-controls={focusId}
              disabled={busy}
              onClick={() => setFocusOpen(true)}
            >
              {S.savedNotesFocus(stored.focus)}
            </button>
          )}
        </>}
      </div>
      {busy && (
        <p className="note-loading status-line" role="status"><BrandMark active />{S.generatingNotes}</p>
      )}
      {stored && stored.redacted_items > 0 && !busy && (
        <p className="notes-privacy-badge">{S.shieldedItems(stored.redacted_items)}</p>
      )}
      {stored?.outdated && !busy && (
        <div className="notes-outdated" role="status">
          <p className="notes-hint"><Icon name="alert" size={15} />{S.notesOutdated}</p>
          <button className="btn btn-secondary" disabled={!canGenerate} onClick={regenerate}>
            {S.regenerateNotes}
          </button>
        </div>
      )}
      {draft && !busy && <div className="notes-content" inert={transcriptEditing}>
        <NotesBody notes={draft} names={speakers.map((s) => s.name)} onSave={onSave}
          syncing={transcriptEditing}
          completedActions={completedActions} onActionToggle={onActionToggle}
          isActionToggleDisabled={isActionToggleDisabled}
          segments={segments} onJumpToSegment={onJumpToSegment} />
      </div>}
      {destination && (
        <Confirm
          title={draft ? S.confirmRegenerateTitle : S.generateNotes}
          body={[(stored?.edited || saving) && S.confirmRegenerateBody,
            `Confirm you have permission to send the transcript, scratchpad, live markers, bookmarks and focus to ${destination}.`,
            S.consentCrossBorder].filter(Boolean).join(" ")}
          confirmLabel={draft ? S.regenerateNotes : S.generateNotes}
          onConfirm={generate}
          onCancel={() => setDestination(null)}
        />
      )}
    </section>
  );
});

function replaced<T>(list: T[], i: number, edit: (item: T) => T | null): T[] {
  const item = list[i];
  if (item === undefined) return list;
  const value = edit(item);
  return value === null ? list.filter((_, j) => j !== i) : list.map((x, j) => (j === i ? value : x));
}

const initial = (assignee: string | null) => (assignee?.trim()[0] ?? "").toUpperCase();

type CitationProps = Pick<Props, "segments" | "onJumpToSegment">;

function Citations({ sources, segments, onJumpToSegment }: CitationProps & { sources: readonly number[] }) {
  const citations = noteCitations(sources, segments);
  if (citations.length === 0) return null;
  return <span className="note-citations">
    {citations.map(({ index, timestamp }) => (
      <button key={index} type="button" className="note-citation mono" aria-label={S.jumpToCitation(timestamp)}
        data-preview={segments[index]?.text} onClick={() => onJumpToSegment(index)}>{timestamp}</button>
    ))}
  </span>;
}

function NotesBody({ notes, names, onSave, syncing, completedActions, onActionToggle, isActionToggleDisabled, ...citationProps }: CitationProps & {
  notes: Notes;
  names: string[];
  onSave: Props["onSave"];
  syncing: boolean;
  completedActions: string[];
  onActionToggle: (key: string) => void;
  isActionToggleDisabled: (key: string) => boolean;
}) {
  const h = S.notesHeadings[notes.lang];
  const [collapsed, setCollapsed] = useState<Set<number>>(() => new Set());
  return (
    <>
      <div className="notes-block notes-summary">
        <h3>{h.summary}</h3>
        <p className="notes-lead">
          <Editable label="Edit summary" text={notes.summary} placeholder="Add a summary" onSave={(summary) => onSave((current) => ({ ...current, summary }))} />
          <Icon name="edit" size={14} />
        </p>
      </div>

      <div className="notes-block">
        <div className="notes-block-head">
          <h3>{h.decisions} <Count value={notes.decisions.length} /></h3>
          <AddNote label={S.addDecision} onAdd={(text) => onSave((current) => addNoteItem(current, { kind: "decision", text }))} />
        </div>
        {notes.decisions.length > 0 && (
          <ul className="decisions-list">
            {notes.decisions.map((d, i) => (
              <li key={i} className="note-row">
                <Icon name="check" size={14} />
                <span>
                  <Editable label={`Edit decision ${i + 1}`} text={d} onSave={(text) => onSave((current) => editDecision(current, i, text))} />
                  <Citations sources={notes.decision_sources[i] ?? []} {...citationProps} />
                </span>
                <DeleteNote label="Delete decision" onDelete={() => onSave((current) => editDecision(current, i, ""))} />
              </li>
            ))}
          </ul>
        )}
      </div>

      <div className="notes-block">
        <div className="notes-block-head">
          <h3>{h.actions} <Count value={notes.action_items.length} /></h3>
          <AddNote label={S.addAction} onAdd={(text) => onSave((current) => addNoteItem(current, { kind: "action", text }))} />
        </div>
        {notes.action_items.length > 0 && (
          <ul className="action-items">
            {keyedActions(notes.action_items).map(({ item: a, key }, i) => {
              const set = (edit: (item: typeof a) => typeof a | null, options?: NotesEditOptions) =>
                onSave((current) => {
                  const action_items = replaced(current.action_items, i, edit);
                  return action_items === current.action_items ? current : { ...current, action_items };
                }, options);
              const setTask = (task: string) => set((item) => task ? { ...item, task } : null, {
                kind: "action", change: task ? { kind: "edit" } : { kind: "remove", index: i },
              });
              const who = assigneeIndex(a.assignee, names);
              const checked = completedActions.includes(key);
              return (
                <li key={key} className="action-item note-row" data-completed={checked || undefined}>
                  <input type="checkbox" checked={checked} disabled={isActionToggleDisabled(key)}
                    aria-label={S.completeAction(a.task)} onChange={() => onActionToggle(key)} />
                  <span className="action-body">
                    <span>
                      <Editable label={`Edit action item ${i + 1}`} className="action-task" text={a.task} syncing={syncing} onSave={setTask} />
                      <Citations sources={a.sources} {...citationProps} />
                    </span>
                    <span className="action-meta">
                      <span
                        className={who === null ? "avatar unknown" : "avatar"}
                        style={who === null ? undefined : { background: speakerColor(who), color: speakerInk(who) }}
                        aria-hidden="true"
                      >
                        {initial(a.assignee)}
                      </span>
                      <Editable label={`Edit assignee for action item ${i + 1}`} text={a.assignee ?? ""} placeholder={S.notesAssignee} onSave={(assignee) => set((item) => ({ ...item, assignee: assignee || null }))} />
                      <span className="meta-divider" />
                      <Editable label={`Edit due date for action item ${i + 1}`} text={a.due ?? ""} placeholder={S.notesDue} onSave={(due) => set((item) => ({ ...item, due: due || null }))} />
                    </span>
                  </span>
                  <DeleteNote label="Delete action item" disabled={isActionToggleDisabled(key)} onDelete={() => setTask("")} />
                </li>
              );
            })}
          </ul>
        )}
      </div>

      <div className="notes-block">
        <div className="notes-block-head">
          <h3>{h.topics} <Count value={notes.topics.length} /></h3>
          <AddNote label={S.addTopic} onAdd={(text) => onSave((current) => addNoteItem(current, { kind: "topic", text }))} />
        </div>
        {notes.topics.map((t, i) => {
          const set = (edit: (topic: typeof t) => typeof t | null) =>
            onSave((current) => ({ ...current, topics: replaced(current.topics, i, edit) }));
          const setTitle = (title: string) => {
            if (!title) setCollapsed((current) => remapCollapsedTopics(current, i));
            set((topic) => title ? { ...topic, title } : null);
          };
          const expanded = !collapsed.has(i);
          return (
            <div key={i} className="notes-topic">
              <div className="topic-head note-row">
                <button className="icon-btn small" aria-label={`${expanded ? "Collapse" : "Expand"} ${t.title}`} aria-expanded={expanded}
                  onClick={() => setCollapsed((current) => {
                    const next = new Set(current);
                    if (next.has(i)) next.delete(i);
                    else next.add(i);
                    return next;
                  })}><Icon name={expanded ? "down" : "right"} size={14} /></button>
                <span>
                  <Editable label={`Edit topic ${i + 1} title`} className="topic-title" text={t.title} onSave={setTitle} />
                  <Citations sources={t.sources} {...citationProps} />
                </span>
                <Count value={t.points.length} />
                <DeleteNote label="Delete topic" onDelete={() => setTitle("")} />
              </div>
              {expanded && (
                <div className="topic-content">
                  <ul>
                    {t.points.map((p, j) => (
                      <li key={j} className="note-row">
                        <Editable label={`Edit point ${j + 1} for topic ${i + 1}`} text={p} onSave={(point) => set((topic) => ({ ...topic, points: replaced(topic.points, j, () => point || null) }))} />
                        <DeleteNote label="Delete topic point" onDelete={() => set((topic) => ({ ...topic, points: replaced(topic.points, j, () => null) }))} />
                      </li>
                    ))}
                  </ul>
                  <AddNote label={S.addTopicPoint} onAdd={(text) => onSave((current) => addNoteItem(current, { kind: "point", topicIndex: i, text }))} />
                </div>
              )}
            </div>
          );
        })}
      </div>
    </>
  );
}

function Count({ value }: { value: number }) {
  return <span className="note-count">{value}</span>;
}

function DeleteNote({ label, disabled, onDelete }: { label: string; disabled?: boolean; onDelete: () => void }) {
  return <button className="icon-btn small note-delete" aria-label={label} title={label} disabled={disabled} onClick={onDelete}><Icon name="close" size={13} /></button>;
}

function AddNote({ label, onAdd }: { label: string; onAdd: (text: string) => void }) {
  const [adding, setAdding] = useState(false);
  return adding ? (
    <InlineInput
      initial=""
      className="note-add-input"
      label={label}
      onDone={(value) => {
        setAdding(false);
        onAdd(value);
      }}
    />
  ) : (
    <button className="note-add" aria-label={label} onClick={() => setAdding(true)}>{S.add}</button>
  );
}

function Editable({ text, label, placeholder, className, syncing = false, onSave }: {
  text: string;
  label: string;
  placeholder?: string;
  className?: string;
  syncing?: boolean;
  onSave: (text: string) => void;
}) {
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const node = ref.current;
    if (!syncing && node && document.activeElement !== node && node.textContent !== text) {
      node.textContent = text;
    }
  }, [syncing, text]);
  return (
    <span
      ref={ref}
      key={text}
      className={className ? `editable ${className}` : "editable"}
      contentEditable="plaintext-only"
      role="textbox"
      aria-label={label}
      suppressContentEditableWarning
      spellCheck={false}
      data-placeholder={placeholder}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing) return;
        if (e.key === "Enter") {
          e.preventDefault();
          e.currentTarget.blur();
        } else if (e.key === "Escape") {
          e.currentTarget.textContent = text;
          e.currentTarget.blur();
        }
      }}
      onBlur={(e) => {
        const value = (e.currentTarget.textContent ?? "").trim();
        if (value === text) {
          if (e.currentTarget.textContent !== text) e.currentTarget.textContent = text;
          return;
        }
        if (e.currentTarget.textContent !== value) e.currentTarget.textContent = value;
        onSave(value);
      }}
    >
      {text}
    </span>
  );
}
