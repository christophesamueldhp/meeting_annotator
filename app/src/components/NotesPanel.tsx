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
  id: string;
  stored: StoredNotes | null;
  speakers: Speaker[];
  busy: boolean;
  onGenerating: (generating: boolean) => void;
  onError: (e: unknown) => void;
  onNotice: (message: string) => void;
  onChange: (stored: StoredNotes) => void;
}

export function NotesPanel({ id, stored, speakers, busy, onGenerating, onError, onNotice, onChange }: Props) {
  const [lang, setLang] = useState<NotesLang>(stored?.notes.lang ?? "id");
  const [confirming, setConfirming] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [draft, setDraft] = useState<Notes | null>(stored?.notes ?? null);
  const currentDraft = useRef(draft);
  const saving = useRef(0);
  const generation = useRef<{ cancelled: boolean; sent: boolean } | null>(null);

  useEffect(() => {
    if (saving.current > 0) return;
    const notes = stored?.notes ?? null;
    currentDraft.current = notes;
    setDraft(notes);
  }, [stored]);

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

  const regenerate = () => (stored?.edited || saving.current > 0 ? setConfirming(true) : generate());

  const save = (edit: NotesEdit) => {
    if (!currentDraft.current) return;
    const notes = edit(currentDraft.current);
    if (notes === currentDraft.current) return;
    currentDraft.current = notes;
    setDraft(notes);
    saving.current += 1;
    void notesSaves.enqueue(id, async () => {
      try {
        onChange(await api.saveNotes(id, notes));
      } catch (e) {
        onError(e);
      } finally {
        saving.current -= 1;
      }
    });
  };

  async function copyNotes() {
    if (!currentDraft.current) return;
    try {
      await copyMarkdown(notesToMarkdown(currentDraft.current));
      onNotice(S.notesCopied);
    } catch {
      onNotice(S.copyFailed);
    }
  }

  return (
    <section className="notes" aria-label={S.notes}>
      <div className="section-head">
        <h2 className="section-title">{S.notes}</h2>
        <div className="section-tools">
          <select aria-label={S.notesLanguage} value={lang} disabled={busy} onChange={(e) => {
            const value = e.target.value;
            if (value === "id" || value === "en") setLang(value);
          }}>
            <option value="id">{S.notesLangs.id}</option>
            <option value="en">{S.notesLangs.en}</option>
          </select>
          {draft && !busy && <button className="btn btn-secondary compact" onClick={copyNotes}>{S.copyNotes}</button>}
          {stored ? (
            <button
              className="icon-btn small"
              aria-label={S.regenerateNotesLabel}
              title={S.regenerateNotesLabel}
              disabled={busy}
              onClick={regenerate}
            >
              <Icon name="regenerate" size={14} />
            </button>
          ) : (
            <button className="btn btn-primary" disabled={busy} onClick={generate}>
              {busy ? S.generatingNotes : S.generateNotes}
            </button>
          )}
          {busy && (
            <button className="btn btn-secondary" disabled={cancelling} onClick={cancel}>
              {cancelling ? S.cancelling : S.cancel}
            </button>
          )}
        </div>
      </div>
      {!stored && !busy && <p className="notes-hint">{S.notesEmpty}</p>}
      {stored && busy && <p className="notes-hint">{S.generatingNotes}</p>}
      {stored?.outdated && !busy && (
        <div className="notes-outdated" role="status">
          <p className="notes-hint">{S.notesOutdated}</p>
          <button className="btn btn-secondary" onClick={regenerate}>
            {S.regenerateNotes}
          </button>
        </div>
      )}
      {draft && !busy && <NotesBody notes={draft} names={speakers.map((s) => s.name)} onSave={save} />}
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

function NotesBody({ notes, names, onSave }: { notes: Notes; names: string[]; onSave: (edit: NotesEdit) => void }) {
  const h = S.notesHeadings[notes.lang];
  return (
    <>
      <p className="notes-lead">
        <Editable text={notes.summary} placeholder={h.summary} onSave={(summary) => onSave((current) => ({ ...current, summary }))} />
      </p>

      <div className="notes-block">
        <div className="notes-block-head">
          <h3>{h.decisions}</h3>
          <AddNote label={S.addDecision} onAdd={(text) => onSave((current) => addNoteItem(current, { kind: "decision", text }))} />
        </div>
        {notes.decisions.length > 0 && (
          <ul>
            {notes.decisions.map((d, i) => (
              <li key={i}>
                <Editable text={d} onSave={(text) => onSave((current) => ({ ...current, decisions: replaced(current.decisions, i, () => text || null) }))} />
              </li>
            ))}
          </ul>
        )}
      </div>

      <div className="notes-block">
        <div className="notes-block-head">
          <h3>{h.actions}</h3>
          <AddNote label={S.addAction} onAdd={(text) => onSave((current) => addNoteItem(current, { kind: "action", text }))} />
        </div>
        {notes.action_items.length > 0 && (
          <ul className="action-items">
            {notes.action_items.map((a, i) => {
              const set = (edit: (item: typeof a) => typeof a | null) =>
                onSave((current) => ({ ...current, action_items: replaced(current.action_items, i, edit) }));
              const who = assigneeIndex(a.assignee, names);
              return (
                <li key={i} className="action-item">
                  <span
                    className={who === null ? "avatar unknown" : "avatar"}
                    style={who === null ? undefined : { background: speakerColor(who), color: speakerInk(who) }}
                    aria-hidden="true"
                  >
                    {initial(a.assignee)}
                  </span>
                  <span className="action-body">
                    <Editable text={a.task} onSave={(task) => set((item) => task ? { ...item, task } : null)} />
                    <span className="action-meta">
                      <Editable text={a.assignee ?? ""} placeholder={S.notesAssignee} onSave={(assignee) => set((item) => ({ ...item, assignee: assignee || null }))} />
                      {", "}
                      <Editable text={a.due ?? ""} placeholder={S.notesDue} onSave={(due) => set((item) => ({ ...item, due: due || null }))} />
                    </span>
                  </span>
                </li>
              );
            })}
          </ul>
        )}
      </div>

      <div className="notes-block">
        <div className="notes-block-head">
          <h3>{h.topics}</h3>
          <AddNote label={S.addTopic} onAdd={(text) => onSave((current) => addNoteItem(current, { kind: "topic", text }))} />
        </div>
        {notes.topics.map((t, i) => {
          const set = (edit: (topic: typeof t) => typeof t | null) =>
            onSave((current) => ({ ...current, topics: replaced(current.topics, i, edit) }));
          return (
            <div key={i} className="notes-topic">
              <div className="notes-block-head">
                <Editable className="topic-title" text={t.title} onSave={(title) => set((topic) => title ? { ...topic, title } : null)} />
                <AddNote label={S.addTopicPoint} onAdd={(text) => onSave((current) => addNoteItem(current, { kind: "point", topicIndex: i, text }))} />
              </div>
              {t.points.length > 0 && (
                <ul>
                  {t.points.map((p, j) => (
                    <li key={j}>
                      <Editable text={p} onSave={(point) => set((topic) => ({ ...topic, points: replaced(topic.points, j, () => point || null) }))} />
                    </li>
                  ))}
                </ul>
              )}
            </div>
          );
        })}
      </div>
    </>
  );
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
