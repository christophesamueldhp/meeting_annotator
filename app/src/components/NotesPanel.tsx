import { useRef, useState } from "react";
import { api, type Notes, type NotesLang, type StoredNotes } from "../api";
import { S } from "../strings";
import { Confirm } from "./Confirm";

interface Props {
  id: string;
  stored: StoredNotes | null;
  onError: (e: unknown) => void;
  onChange: (stored: StoredNotes) => void;
}

/** Generate, show and edit a meeting's notes (meeting-notes spec §4.4). */
export function NotesPanel({ id, stored, onError, onChange }: Props) {
  const [lang, setLang] = useState<NotesLang>(stored?.notes.lang ?? "id");
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  // Saves still in flight count as edits, so Regenerate right after an edit still asks first.
  const saving = useRef(0);

  async function generate() {
    setConfirming(false);
    setBusy(true);
    try {
      onChange(await api.generateNotes(id, lang));
    } catch (e) {
      onError(e);
    }
    setBusy(false);
  }

  const save = (notes: Notes) => {
    saving.current += 1;
    api
      .saveNotes(id, notes)
      .then(onChange)
      .catch(onError)
      .finally(() => (saving.current -= 1));
  };

  return (
    <section className="notes">
      <div className="row">
        <h3>{S.notes}</h3>
        <div className="row-actions">
          <select aria-label={S.notesLanguage} value={lang} disabled={busy} onChange={(e) => setLang(e.target.value as NotesLang)}>
            <option value="id">{S.notesLangs.id}</option>
            <option value="en">{S.notesLangs.en}</option>
          </select>
          <button
            className={stored ? "secondary" : "primary"}
            disabled={busy}
            onClick={() => (stored?.edited || saving.current > 0 ? setConfirming(true) : generate())}
          >
            {busy ? S.generatingNotes : stored ? S.regenerateNotes : S.generateNotes}
          </button>
        </div>
      </div>
      {stored && !busy && <NotesBody notes={stored.notes} onSave={save} />}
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

/** Replaces item `i`, or removes it when `value` is null. */
function replaced<T>(list: T[], i: number, value: T | null): T[] {
  return value === null ? list.filter((_, j) => j !== i) : list.map((x, j) => (j === i ? value : x));
}

function NotesBody({ notes, onSave }: { notes: Notes; onSave: (notes: Notes) => void }) {
  const h = S.notesHeadings[notes.lang];
  return (
    <div className="notes-body">
      <h4>{h.summary}</h4>
      <Editable text={notes.summary} placeholder={h.summary} onSave={(summary) => onSave({ ...notes, summary })} />

      {notes.decisions.length > 0 && (
        <>
          <h4>{h.decisions}</h4>
          <ul>
            {notes.decisions.map((d, i) => (
              <li key={i}>
                <Editable text={d} onSave={(t) => onSave({ ...notes, decisions: replaced(notes.decisions, i, t || null) })} />
              </li>
            ))}
          </ul>
        </>
      )}

      {notes.action_items.length > 0 && (
        <>
          <h4>{h.actions}</h4>
          <ul>
            {notes.action_items.map((a, i) => {
              const set = (item: typeof a | null) => onSave({ ...notes, action_items: replaced(notes.action_items, i, item) });
              return (
                <li key={i}>
                  <Editable text={a.task} onSave={(task) => set(task ? { ...a, task } : null)} />
                  <span className="action-meta">
                    {" — "}
                    <Editable text={a.owner ?? ""} placeholder={S.notesOwner} onSave={(owner) => set({ ...a, owner: owner || null })} />
                    {", "}
                    <Editable text={a.due ?? ""} placeholder={S.notesDue} onSave={(due) => set({ ...a, due: due || null })} />
                  </span>
                </li>
              );
            })}
          </ul>
        </>
      )}

      {notes.topics.length > 0 && (
        <>
          <h4>{h.topics}</h4>
          {notes.topics.map((t, i) => {
            const set = (topic: typeof t | null) => onSave({ ...notes, topics: replaced(notes.topics, i, topic) });
            return (
              <div key={i} className="notes-topic">
                <strong>
                  <Editable text={t.title} onSave={(title) => set(title ? { ...t, title } : null)} />
                </strong>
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
        </>
      )}
    </div>
  );
}

/** Text edited in place: Enter or blur saves the trimmed text, Escape restores it. */
function Editable({ text, placeholder, onSave }: { text: string; placeholder?: string; onSave: (text: string) => void }) {
  return (
    <span
      // Keyed on the text so an outside change remounts the node instead of fighting the edit.
      key={text}
      className="editable"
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
