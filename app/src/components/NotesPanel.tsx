import { useEffect, useRef, useState } from "react";
import { api, type Notes, type NotesLang, type Speaker, type StoredNotes } from "../api";
import { copyMarkdown, notesToMarkdown } from "../lib/markdown";
import { addNoteItem } from "../lib/noteItems";
import { notesSaves } from "../lib/saveQueue";
import { assigneeIndex, speakerColor, speakerInk } from "../lib/timeline";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { Icon } from "./Icon";
import { InlineInput } from "./InlineInput";

interface Props {
  panelId: string;
  id: string;
  stored: StoredNotes | null;
  draft: Notes | null;
  saving: boolean;
  initialLang: NotesLang;
  completedActions: string[];
  onActionToggle: (key: string) => void;
  onSave: (edit: NotesEdit) => void;
  speakers: Speaker[];
  busy: boolean;
  onGenerating: (generating: boolean) => void;
  onError: (e: unknown) => void;
  onNotice: (message: string) => void;
  onChange: (stored: StoredNotes) => void;
}

export function NotesPanel({ panelId, id, stored, draft, saving, initialLang, completedActions, onActionToggle, onSave, speakers, busy, onGenerating, onError, onNotice, onChange }: Props) {
  const [selectedLang, setLang] = useState<NotesLang | null>(null);
  const lang = selectedLang ?? draft?.lang ?? initialLang;
  const [confirming, setConfirming] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const generation = useRef<{ cancelled: boolean; sent: boolean } | null>(null);

  useEffect(() => {
    if (!busy) setCancelling(false);
  }, [busy]);

  async function generate() {
    if (busy || generation.current) return;
    const request = { cancelled: false, sent: false };
    generation.current = request;
    setConfirming(false);
    onGenerating(true);
    try {
      await notesSaves.settled(id);
      if (request.cancelled) return;
      request.sent = true;
      onChange(await api.generateNotes(id, lang));
    } catch (e) {
      if (e !== "cancelled") onError(e);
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

  async function copyNotes() {
    if (!draft) return;
    try {
      await copyMarkdown(notesToMarkdown(draft));
      onNotice(S.notesCopied);
    } catch {
      onNotice(S.copyFailed);
    }
  }

  return (
    <section className="notes" id={panelId} aria-labelledby={`${panelId}-heading`}>
      <div className="section-head">
        <h2 className="section-title" id={`${panelId}-heading`}>{S.notes}</h2>
        <div className="section-tools">
          <select aria-label={S.notesLanguage} value={lang} disabled={busy} onChange={(e) => {
            const value = e.target.value;
            if (value === "id" || value === "en") setLang(value);
          }}>
            <option value="id">{S.notesLangs.id}</option>
            <option value="en">{S.notesLangs.en}</option>
          </select>
          {draft && !busy && <button className="btn btn-secondary compact" onClick={copyNotes}><Icon name="copy" size={14} />{S.copyNotes}</button>}
          {draft ? (
            <button
              className="btn btn-secondary compact"
              aria-label={S.regenerateNotesLabel}
              title={S.regenerateNotesLabel}
              disabled={busy}
              onClick={regenerate}
            >
              <Icon name="regenerate" size={14} />
              {S.regenerateNotes}
            </button>
          ) : (
            <button className="btn btn-primary" disabled={busy} onClick={generate}>
              {S.generateNotes}
            </button>
          )}
          {busy && (
            <button className="btn btn-secondary" disabled={cancelling} onClick={cancel}>
              {cancelling ? S.cancelling : S.cancel}
            </button>
          )}
        </div>
      </div>
      {!draft && !busy && <p className="notes-hint empty-notes">{S.notesEmpty}</p>}
      {busy && (
        <div className="note-loading" role="status">
          <p>{S.generatingNotes}</p>
          <div className="note-skeleton" aria-hidden="true"><span /><span /><span /><span /><span /></div>
        </div>
      )}
      {stored?.outdated && !busy && (
        <div className="notes-outdated" role="status">
          <p className="notes-hint"><Icon name="alert" size={15} />{S.notesOutdated}</p>
          <button className="btn btn-secondary" onClick={regenerate}>
            {S.regenerateNotes}
          </button>
        </div>
      )}
      {draft && !busy && <NotesBody notes={draft} names={speakers.map((s) => s.name)} onSave={onSave}
        completedActions={completedActions} onActionToggle={onActionToggle} />}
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

function NotesBody({ notes, names, onSave, completedActions, onActionToggle }: {
  notes: Notes;
  names: string[];
  onSave: (edit: NotesEdit) => void;
  completedActions: string[];
  onActionToggle: (key: string) => void;
}) {
  const h = S.notesHeadings.en;
  const [collapsed, setCollapsed] = useState<Set<number>>(() => new Set());
  const occurrences = new Map<string, number>();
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
                <Editable text={d} onSave={(text) => onSave((current) => ({ ...current, decisions: replaced(current.decisions, i, () => text || null) }))} />
                <DeleteNote label="Delete decision" onDelete={() => onSave((current) => ({ ...current, decisions: replaced(current.decisions, i, () => null) }))} />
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
            {notes.action_items.map((a, i) => {
              const set = (edit: (item: typeof a) => typeof a | null) =>
                onSave((current) => ({ ...current, action_items: replaced(current.action_items, i, edit) }));
              const who = assigneeIndex(a.assignee, names);
              const occurrence = occurrences.get(a.task) ?? 0;
              occurrences.set(a.task, occurrence + 1);
              const key = JSON.stringify([a.task, occurrence]);
              const checked = completedActions.includes(key);
              return (
                <li key={key} className="action-item note-row" data-completed={checked || undefined}>
                  <input type="checkbox" checked={checked} aria-label={`Complete: ${a.task}`} onChange={() => onActionToggle(key)} />
                  <span className="action-body">
                    <Editable className="action-task" text={a.task} onSave={(task) => set((item) => task ? { ...item, task } : null)} />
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
                  <DeleteNote label="Delete action item" onDelete={() => {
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
                <Editable className="topic-title" text={t.title} onSave={(title) => set((topic) => title ? { ...topic, title } : null)} />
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

function DeleteNote({ label, onDelete }: { label: string; onDelete: () => void }) {
  return <button className="icon-btn small note-delete" aria-label={label} title={label} onClick={onDelete}><Icon name="close" size={13} /></button>;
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
