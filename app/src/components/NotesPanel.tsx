import { useRef, useState } from "react";
import { api, type Notes, type NotesLang, type Speaker, type StoredNotes } from "../api";
import { assigneeIndex, speakerColor, speakerInk } from "../lib/timeline";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { Icon } from "./Icon";

interface Props {
  id: string;
  stored: StoredNotes | null;
  speakers: Speaker[];
  busy: boolean;
  onGenerating: (generating: boolean) => void;
  onError: (e: unknown) => void;
  onChange: (stored: StoredNotes) => void;
}

export function NotesPanel({ id, stored, speakers, busy, onGenerating, onError, onChange }: Props) {
  const [lang, setLang] = useState<NotesLang>(stored?.notes.lang ?? "id");
  const [confirming, setConfirming] = useState(false);
  const saving = useRef(0);

  async function generate() {
    setConfirming(false);
    onGenerating(true);
    try {
      onChange(await api.generateNotes(id, lang));
    } catch (e) {
      onError(e);
    }
    onGenerating(false);
  }

  const regenerate = () => (stored?.edited || saving.current > 0 ? setConfirming(true) : generate());

  const save = (notes: Notes) => {
    saving.current += 1;
    api
      .saveNotes(id, notes)
      .then(onChange)
      .catch(onError)
      .finally(() => (saving.current -= 1));
  };

  return (
    <section className="notes" aria-label={S.notes}>
      <div className="section-head">
        <h2 className="section-title">{S.notes}</h2>
        <div className="section-tools">
          <select aria-label={S.notesLanguage} value={lang} disabled={busy} onChange={(e) => setLang(e.target.value as NotesLang)}>
            <option value="id">{S.notesLangs.id}</option>
            <option value="en">{S.notesLangs.en}</option>
          </select>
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
      {stored && !busy && <NotesBody notes={stored.notes} names={speakers.map((s) => s.name)} onSave={save} />}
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

function replaced<T>(list: T[], i: number, value: T | null): T[] {
  return value === null ? list.filter((_, j) => j !== i) : list.map((x, j) => (j === i ? value : x));
}

const initial = (assignee: string | null) => (assignee?.trim()[0] ?? "").toUpperCase();

function NotesBody({ notes, names, onSave }: { notes: Notes; names: string[]; onSave: (notes: Notes) => void }) {
  const h = S.notesHeadings[notes.lang];
  return (
    <>
      <p className="notes-lead">
        <Editable text={notes.summary} placeholder={h.summary} onSave={(summary) => onSave({ ...notes, summary })} />
      </p>

      {notes.decisions.length > 0 && (
        <div className="notes-block">
          <h3>{h.decisions}</h3>
          <ul>
            {notes.decisions.map((d, i) => (
              <li key={i}>
                <Editable text={d} onSave={(t) => onSave({ ...notes, decisions: replaced(notes.decisions, i, t || null) })} />
              </li>
            ))}
          </ul>
        </div>
      )}

      {notes.action_items.length > 0 && (
        <div className="notes-block">
          <h3>{h.actions}</h3>
          <ul className="action-items">
            {notes.action_items.map((a, i) => {
              const set = (item: typeof a | null) => onSave({ ...notes, action_items: replaced(notes.action_items, i, item) });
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
                    <Editable text={a.task} onSave={(task) => set(task ? { ...a, task } : null)} />
                    <span className="action-meta">
                      <Editable text={a.assignee ?? ""} placeholder={S.notesAssignee} onSave={(assignee) => set({ ...a, assignee: assignee || null })} />
                      {", "}
                      <Editable text={a.due ?? ""} placeholder={S.notesDue} onSave={(due) => set({ ...a, due: due || null })} />
                    </span>
                  </span>
                </li>
              );
            })}
          </ul>
        </div>
      )}

      {notes.topics.length > 0 && (
        <div className="notes-block">
          <h3>{h.topics}</h3>
          {notes.topics.map((t, i) => {
            const set = (topic: typeof t | null) => onSave({ ...notes, topics: replaced(notes.topics, i, topic) });
            return (
              <div key={i} className="notes-topic">
                <Editable className="topic-title" text={t.title} onSave={(title) => set(title ? { ...t, title } : null)} />
                <ul>
                  {t.points.map((p, j) => (
                    <li key={j}>
                      <Editable text={p} onSave={(point) => set({ ...t, points: replaced(t.points, j, point || null) })} />
                    </li>
                  ))}
                </ul>
              </div>
            );
          })}
        </div>
      )}
    </>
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
