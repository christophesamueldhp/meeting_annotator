import { useEffect, useRef, useState, type ReactNode } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { api, type ExportFormat, type MeetingDetail, type Meta, type Speaker } from "../api";
import { formatTimestamp } from "../format";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { NotesPanel } from "./NotesPanel";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

const EXPORTS: { format: ExportFormat; label: string; ext: string }[] = [
  { format: "markdown", label: S.exportMarkdown, ext: "md" },
  { format: "docx", label: S.exportWord, ext: "docx" },
  { format: "json", label: S.exportJson, ext: "json" },
];
const NEW_SPEAKER = "__new__";

interface Props {
  meta: Meta;
  onError: (e: unknown) => void;
  onNotice: (message: string) => void;
  onTranscribe: (numSpeakers: number | null) => void;
  onDelete: () => void;
  onRenamed: (meta: Meta) => void;
}

export function TranscriptPane({ meta, onError, onNotice, onTranscribe, onDelete, onRenamed }: Props) {
  const [detail, setDetail] = useState<MeetingDetail | null>(null);
  const [dialog, setDialog] = useState<"retranscribe" | "delete" | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [speakers, setSpeakers] = useState<number | null>(meta.num_speakers);
  const audio = useRef<HTMLAudioElement>(null);

  // `meta` changes whenever the backend reports an update, e.g. after "Transcribe again".
  useEffect(() => {
    api.getMeeting(meta.id).then(setDetail).catch(onError);
  }, [meta]); // eslint-disable-line react-hooks/exhaustive-deps

  const transcript = detail?.transcript;
  if (!detail || !transcript) return null;
  const id = meta.id;

  const update = (request: Promise<MeetingDetail>) => request.then(setDetail).catch(onError);

  function play(start: number) {
    const player = audio.current;
    if (!player) return;
    player.currentTime = start;
    player.play().catch(() => {});
  }

  async function exportAs(format: ExportFormat, ext: string) {
    const fileName = meta.title.replace(/[/:]/g, "-");
    const path = await save({ defaultPath: `${fileName}.${ext}`, filters: [{ name: format, extensions: [ext] }] });
    if (!path) return;
    try {
      await api.exportMeeting(id, format, path);
      onNotice(S.exported(path));
    } catch (e) {
      onError(e);
    }
  }

  async function renameMeeting(title: string) {
    setRenaming(false);
    if (!title.trim() || title === meta.title) return;
    try {
      onRenamed(await api.renameMeeting(id, title));
    } catch (e) {
      onError(e);
    }
  }

  return (
    <div className="pane-body">
      <header className="transcript-header">
        {renaming ? (
          <InlineInput initial={meta.title} className="title-input" onDone={renameMeeting} />
        ) : (
          <PaneHeader meta={meta} />
        )}
        <div className="actions">
          <Menu label={S.exportMenu}>
            {EXPORTS.map((x) => (
              <button key={x.format} onClick={() => exportAs(x.format, x.ext)}>
                {x.label}
              </button>
            ))}
          </Menu>
          <Menu label={S.moreMenu}>
            <button onClick={() => setRenaming(true)}>{S.renameMeeting}</button>
            <button onClick={() => setDialog("retranscribe")}>{S.transcribeAgain}</button>
            <button className="danger-text" onClick={() => setDialog("delete")}>
              {S.delete}
            </button>
          </Menu>
        </div>
      </header>
      {meta.error && <p className="muted">{meta.error}</p>}

      <SpeakerChips speakers={detail.speakers} onRename={(label, name) => update(api.renameSpeaker(id, label, name))} />
      <audio ref={audio} className="player" controls src={convertFileSrc(detail.audio_path)} />

      <NotesPanel
        id={id}
        stored={detail.notes}
        onError={onError}
        onChange={(notes) => setDetail((d) => d && { ...d, notes })}
      />

      <ol className="segments">
        {transcript.segments.map((seg, i) => (
          <li key={i} className="segment">
            <button
              className="timestamp"
              title={S.playFrom(formatTimestamp(seg.start))}
              onClick={() => play(seg.start)}
            >
              {formatTimestamp(seg.start)}
            </button>
            <select
              className="speaker"
              aria-label={S.speakerFor(formatTimestamp(seg.start))}
              value={seg.speaker}
              onChange={(e) => update(api.moveSegment(id, i, e.target.value === NEW_SPEAKER ? null : e.target.value))}
            >
              {detail.speakers.map((s) => (
                <option key={s.label} value={s.label}>
                  {s.name}
                </option>
              ))}
              <option value={NEW_SPEAKER}>{S.newSpeaker}</option>
            </select>
            <div
              key={seg.text}
              className="text"
              contentEditable="plaintext-only"
              suppressContentEditableWarning
              spellCheck={false}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  // plaintext-only still inserts a newline on Enter without this.
                  e.preventDefault();
                  if (!e.shiftKey) e.currentTarget.blur();
                } else if (e.key === "Escape") {
                  // Safe because the div is keyed on seg.text: this node either never
                  // needs a further in-place text update (same key), or gets torn down
                  // entirely on the next real change (different key, full remount).
                  e.currentTarget.textContent = seg.text;
                  e.currentTarget.blur();
                }
              }}
              onBlur={(e) => {
                const text = (e.currentTarget.textContent ?? "").trim();
                if (text !== seg.text) update(api.editSegmentText(id, i, text));
              }}
            >
              {seg.text}
            </div>
          </li>
        ))}
      </ol>

      {dialog === "retranscribe" && (
        <Confirm
          title={S.confirmRetranscribeTitle}
          body={S.confirmRetranscribeBody}
          confirmLabel={S.transcribeAgain}
          onConfirm={() => {
            setDialog(null);
            onTranscribe(speakers);
          }}
          onCancel={() => setDialog(null)}
        >
          <SpeakersSelect value={speakers} onChange={setSpeakers} online={meta.system_audio_file !== null} />
        </Confirm>
      )}
      {dialog === "delete" && (
        <Confirm
          title={S.confirmDeleteTitle}
          body={S.confirmDeleteBody}
          confirmLabel={S.delete}
          danger
          onConfirm={onDelete}
          onCancel={() => setDialog(null)}
        />
      )}
    </div>
  );
}

function SpeakerChips({ speakers, onRename }: { speakers: Speaker[]; onRename: (label: string, name: string) => void }) {
  const [editing, setEditing] = useState<string | null>(null);
  return (
    <div className="chips">
      <span className="muted">{S.speakers}</span>
      {speakers.map((s) =>
        editing === s.label ? (
          <InlineInput
            key={s.label}
            initial={s.name}
            className="chip-input"
            onDone={(name) => {
              setEditing(null);
              if (name !== s.name) onRename(s.label, name);
            }}
          />
        ) : (
          <button key={s.label} className="chip" onClick={() => setEditing(s.label)}>
            {s.name} <span aria-hidden="true">✎</span>
          </button>
        ),
      )}
    </div>
  );
}

/** Enter or blur saves, Escape restores; `onDone` fires once. */
function InlineInput({ initial, className, onDone }: { initial: string; className: string; onDone: (value: string) => void }) {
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

/** Dropdown on a native <details>; picking an item closes it. */
function Menu({ label, children }: { label: string; children: ReactNode }) {
  const ref = useRef<HTMLDetailsElement>(null);
  return (
    <details
      className="menu"
      ref={ref}
      onClick={(e) => {
        if ((e.target as HTMLElement).tagName === "BUTTON") ref.current?.removeAttribute("open");
      }}
    >
      <summary>{label}</summary>
      <div className="menu-items">{children}</div>
    </details>
  );
}
