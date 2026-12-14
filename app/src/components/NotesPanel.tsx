import { useEffect, useRef, useState } from "react";
import { api, type Notes, type NotesLang, type NoteTemplate, type Segment, type Speaker, type StoredNotes } from "../api";
import { copyMarkdown, notesToEmail, notesToMarkdown, notesToWhatsApp } from "../lib/markdown";
import { addNoteItem, editDecision, keyedActions, noteCitations } from "../lib/noteItems";
import { notesSaves } from "../lib/saveQueue";
import { assigneeIndex, speakerColor, speakerInk } from "../lib/timeline";
import { isNoteTemplate, S } from "../strings";
import { BrandMark } from "./BrandMark";
import { Confirm } from "./Confirm";
import { Icon } from "./Icon";
import { InlineInput } from "./InlineInput";

interface Props {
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
  onSave: (edit: NotesEdit) => void;
  speakers: Speaker[];
  busy: boolean;
  transcriptEditing: boolean;
  onGenerating: (generating: boolean) => void;
  onError: (e: unknown) => void;
  onNotice: (message: string) => void;
  onChange: (stored: StoredNotes) => void;
}

export function NotesPanel({
  panelId, id, title, createdAt, segments, onJumpToSegment, onFlushAnnotations, stored, draft, saving, initialLang,
  completedActions, onActionToggle, isActionToggleDisabled, onSave, speakers, busy, transcriptEditing, onGenerating, onError, onNotice, onChange,
}: Props) {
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
  const [confirming, setConfirming] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const generation = useRef<{ cancelled: boolean; sent: boolean } | null>(null);

  useEffect(() => {
    if (!busy) setCancelling(false);
  }, [busy]);

  useEffect(() => {
    if (focusOpen) focusInput.current?.focus();
  }, [focusOpen]);

  async function generate() {
    if (busy || transcriptEditing || generation.current) return;
    const request = { cancelled: false, sent: false };
    generation.current = request;
    setConfirming(false);
    onGenerating(true);
    try {
      await notesSaves.settled(id);
      if (request.cancelled) return;
      await onFlushAnnotations();
      if (request.cancelled) return;
      request.sent = true;
      onChange(await api.generateNotes(id, lang, template, focus.trim() || null));
      selectTemplate(null);
      setFocusDraft(null);
      setFocusOpen(false);
    } catch (e) {
      if (!request.cancelled && e !== "cancelled") onError(e);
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

  const regenerate = () => (stored?.edited || saving ? setConfirming(true) : generate());

  async function copyNotes(format: "markdown" | "whatsapp" | "email") {
    if (!draft) return;
    try {
      switch (format) {
        case "markdown":
          await copyMarkdown(notesToMarkdown(draft));
          onNotice(S.notesCopied);
          break;
        case "whatsapp":
          await copyMarkdown(notesToWhatsApp(draft, { title, segments }));
          onNotice(S.whatsAppCopied);
          break;
        case "email":
          await copyMarkdown(notesToEmail(draft, { title, createdAt, completedActions }));
          onNotice(S.emailCopied);
          break;
      }
    } catch {
      onNotice(S.copyFailed);
    }
  }

  return (
    <section className="notes" id={panelId} tabIndex={-1} aria-labelledby={`${panelId}-heading`}>
      <div className="section-head">
        <div className="notes-heading">
          <h2 className="section-title" id={`${panelId}-heading`}>{S.notes}</h2>
          {draft && !busy && <div className="section-tools">
            <button className="btn btn-secondary compact" onClick={() => copyNotes("markdown")}><Icon name="copy" size={14} />{S.copyNotes}</button>
            <button className="btn btn-secondary compact" onClick={() => copyNotes("whatsapp")}><Icon name="copy" size={14} />{S.copyWhatsApp}</button>
            <button className="btn btn-secondary compact" onClick={() => copyNotes("email")}><Icon name="copy" size={14} />{S.copyEmail}</button>
          </div>}
        </div>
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
            <button className="btn btn-primary compact" disabled={!canGenerate} onClick={generate}>
              {S.generateNotes}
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
      </div>
      {!draft && !busy && <p className="notes-hint empty-notes">{S.notesEmpty}</p>}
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
          completedActions={completedActions} onActionToggle={onActionToggle}
          isActionToggleDisabled={isActionToggleDisabled}
          segments={segments} onJumpToSegment={onJumpToSegment} />
      </div>}
      {confirming && (
        <Confirm
          title={S.confirmRegenerateTitle}
          body={S.confirmRegenerateBody}
          confirmLabel={S.regenerateNotes}
          onConfirm={generate}
          onCancel={() => setConfirming(false)}
        />
      )}
    </section>
  );
}

type NotesEdit = (notes: Notes) => Notes;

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
        onClick={() => onJumpToSegment(index)}>{timestamp}</button>
    ))}
  </span>;
}

function NotesBody({ notes, names, onSave, completedActions, onActionToggle, isActionToggleDisabled, ...citationProps }: CitationProps & {
  notes: Notes;
  names: string[];
  onSave: (edit: NotesEdit) => void;
  completedActions: string[];
  onActionToggle: (key: string) => void;
  isActionToggleDisabled: (key: string) => boolean;
}) {
  const h = S.notesHeadings.en;
  const [collapsed, setCollapsed] = useState<Set<number>>(() => new Set());
  return (
    <>
      <div className="notes-block notes-summary">
        <h3>{h.summary}</h3>
        <p className="notes-lead">
          <Editable text={notes.summary} placeholder="Add a summary" onSave={(summary) => onSave((current) => ({ ...current, summary }))} />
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
                  <Editable text={d} onSave={(text) => onSave((current) => editDecision(current, i, text))} />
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
              const set = (edit: (item: typeof a) => typeof a | null) =>
                onSave((current) => ({ ...current, action_items: replaced(current.action_items, i, edit) }));
              const who = assigneeIndex(a.assignee, names);
              const checked = completedActions.includes(key);
              return (
                <li key={key} className="action-item note-row" data-completed={checked || undefined}>
                  <input type="checkbox" checked={checked} disabled={isActionToggleDisabled(key)}
                    aria-label={S.completeAction(a.task)} onChange={() => onActionToggle(key)} />
                  <span className="action-body">
                    <span>
                      <Editable className="action-task" text={a.task} onSave={(task) => set((item) => task ? { ...item, task } : null)} />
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
                      <Editable text={a.assignee ?? ""} placeholder={S.notesAssignee} onSave={(assignee) => set((item) => ({ ...item, assignee: assignee || null }))} />
                      <span className="meta-divider" />
                      <Editable text={a.due ?? ""} placeholder={S.notesDue} onSave={(due) => set((item) => ({ ...item, due: due || null }))} />
                    </span>
                  </span>
                  <DeleteNote label="Delete action item" disabled={isActionToggleDisabled(key)} onDelete={() => {
                    if (checked) onActionToggle(key);
                    set(() => null);
                  }} />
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
                  <Editable className="topic-title" text={t.title} onSave={(title) => set((topic) => title ? { ...topic, title } : null)} />
                  <Citations sources={t.sources} {...citationProps} />
                </span>
                <Count value={t.points.length} />
                <DeleteNote label="Delete topic" onDelete={() => {
                  setCollapsed((current) => new Set([...current].filter((index) => index !== i).map((index) => index > i ? index - 1 : index)));
                  set(() => null);
                }} />
              </div>
              {expanded && (
                <div className="topic-content">
                  <ul>
                    {t.points.map((p, j) => (
                      <li key={j} className="note-row">
                        <Editable text={p} onSave={(point) => set((topic) => ({ ...topic, points: replaced(topic.points, j, () => point || null) }))} />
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

function Editable({ text, placeholder, className, onSave }: { text: string; placeholder?: string; className?: string; onSave: (text: string) => void }) {
  return (
    <span
      key={text}
      className={className ? `editable ${className}` : "editable"}
      contentEditable="plaintext-only"
      role="textbox"
      aria-label={placeholder ?? "Edit note"}
      suppressContentEditableWarning
      spellCheck={false}
      data-placeholder={placeholder}
      onKeyDown={(e) => {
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
        if (value !== text) onSave(value);
      }}
    >
      {text}
    </span>
  );
}
