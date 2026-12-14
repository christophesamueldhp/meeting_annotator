import { useId, useRef, useState } from "react";
import { MAX_MEETING_TAGS, normalizeTags } from "../lib/tags";
import { S } from "../strings";

export function TagEditor({ tags, suggestions, onSave }: {
  tags: readonly string[];
  suggestions: readonly string[];
  onSave: (tags: string[]) => Promise<void>;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const addButton = useRef<HTMLButtonElement>(null);
  const suggestionsId = useId();
  const unused = suggestions.filter((tag) => !tags.includes(tag));

  async function save(next: string[], focusAdd = false) {
    setSaving(true);
    try {
      await onSave(next);
    } finally {
      setSaving(false);
      if (focusAdd) requestAnimationFrame(() => addButton.current?.focus());
    }
  }

  function close() {
    setDraft(null);
    requestAnimationFrame(() => addButton.current?.focus());
  }

  function add(value: string) {
    const next = normalizeTags([...tags, ...value.split(",")]);
    if (next.length === tags.length) close();
    else {
      setDraft(null);
      void save(next, true);
    }
  }

  return (
    <div className="tag-row tag-editor" role="group" aria-label={S.meetingTags}>
      {tags.map((tag) => (
        <span className="series-chip" key={tag}>
          <span className="series-chip-text">#{tag}</span>
          <button type="button" aria-label={S.removeMeetingTag(tag)} disabled={saving}
            onClick={() => { void save(tags.filter((current) => current !== tag)); }}>×</button>
        </span>
      ))}
      {draft === null ? (
        <button type="button" className="series-chip add-tag" ref={addButton} disabled={saving || tags.length >= MAX_MEETING_TAGS}
          title={tags.length >= MAX_MEETING_TAGS ? S.meetingTagLimit(MAX_MEETING_TAGS) : undefined}
          onClick={() => setDraft("")}>{S.addMeetingTag}</button>
      ) : (
        <input className="tag-input" aria-label={S.meetingTagInput} placeholder={S.meetingTagInput}
          autoFocus disabled={saving} list={unused.length ? suggestionsId : undefined} value={draft}
          onChange={(event) => {
            const value = event.currentTarget.value;
            if (value.includes(",")) add(value);
            else setDraft(value);
          }}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing) return;
            if (event.key === "Enter" || event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              if (event.key === "Enter") add(event.currentTarget.value);
              else close();
            }
          }} />
      )}
      {unused.length > 0 && <datalist id={suggestionsId}>{unused.map((tag) => <option key={tag} value={tag} />)}</datalist>}
    </div>
  );
}
