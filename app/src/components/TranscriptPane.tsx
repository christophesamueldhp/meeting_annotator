import { memo, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import {
  api,
  events,
  type ExportFormat,
  type MeetingDetail,
  type Meta,
  type Segment,
  type Settings,
  type Speaker,
} from "../api";
import { formatLongDate, formatTimestamp } from "../format";
import { currentIndex, speakerColor } from "../lib/timeline";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { Icon } from "./Icon";
import { InlineInput } from "./InlineInput";
import { NotesPanel } from "./NotesPanel";
import { PaneHeader } from "./PaneHeader";
import { SpeakerLanes } from "./SpeakerLanes";
import { SpeakersSelect } from "./SpeakersSelect";
import { StatusPane } from "./StatusPane";
import { useEvent } from "../useEvent";

const EXPORTS: { format: ExportFormat; label: string; ext: string }[] = [
  { format: "markdown", label: S.exportMarkdown, ext: "md" },
  { format: "docx", label: S.exportWord, ext: "docx" },
  { format: "json", label: S.exportJson, ext: "json" },
];
const NEW_SPEAKER = "__new__";

interface Props {
  meta: Meta;
  /** Not loaded yet while `null`. A change reloads the meeting: the audio deletion date depends on it. */
  settings: Settings | null;
  onError: (e: unknown) => void;
  onNotice: (message: string) => void;
  onTranscribe: (numSpeakers: number | null) => void;
  onDelete: () => void;
  /** The meeting was renamed or lost its audio. */
  onMetaChanged: (meta: Meta) => void;
  /** A segment moved to another speaker, so the sidebar strip changed. */
  onSegmentsChanged: () => void;
}

export function TranscriptPane({ meta, settings, onError, onNotice, onTranscribe, onDelete, onMetaChanged, onSegmentsChanged }: Props) {
  const [detail, setDetail] = useState<MeetingDetail | null>(null);
  const [dialog, setDialog] = useState<"retranscribe" | "deleteAudio" | "delete" | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [speakers, setSpeakers] = useState<number | null>(meta.num_speakers);
  const [current, setCurrent] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [generatingNotes, setGeneratingNotes] = useState(false);
  const audio = useRef<HTMLAudioElement>(null);
  const titleId = useId();

  // `meta` changes whenever the backend reports an update, e.g. after "Transcribe again".
  useEffect(() => {
    api.getMeeting(meta.id).then(setDetail).catch(onError);
  }, [meta, settings]); // eslint-disable-line react-hooks/exhaustive-deps
  // Notes may finish after the user left and came back, when no request of this pane is waiting.
  useEvent(events.notesDone, (doneId) => {
    if (doneId === meta.id) api.getMeeting(meta.id).then(setDetail).catch(onError);
  });

  const transcript = detail?.transcript;
  if (detail?.transcript_error) {
    return (
      <StatusPane meta={meta} transcriptError={detail.transcript_error} onTranscribe={onTranscribe} onDelete={onDelete} />
    );
  }
  if (!detail || !transcript) return null;
  const id = meta.id;
  const audioDeletedNote = meta.audio_deleted_at !== null ? S.audioDeleted(formatLongDate(meta.audio_deleted_at)) : undefined;
  const audioDeleted = audioDeletedNote !== undefined;
  // `detail` is reloaded a moment after the audio was deleted; until then it still holds a date.
  const audioDeletionNote =
    audioDeleted || detail.audio_deletion_at === null
      ? null
      : detail.audio_deletion_at <= Date.now() / 1000
        ? S.audioDeletedSoon
        : S.audioKeptUntil(formatLongDate(detail.audio_deletion_at));
  const colorOf = new Map(detail.speakers.map((s, i) => [s.label, speakerColor(i)]));
  // Nothing is highlighted until playback has started.
  const playingIndex = current > 0 || playing ? currentIndex(transcript.segments, current) : -1;
  const failedClips = transcript.segments.filter((s) => s.failed).length;
  // The backend refuses a final pass while notes are being generated.
  const notesBusy = generatingNotes || detail.notes_busy;

  const update = (request: Promise<MeetingDetail>) => request.then(setDetail).catch(onError);

  function moveSegment(index: number, speaker: string | null) {
    api
      .moveSegment(id, index, speaker)
      .then((d) => {
        setDetail(d);
        onSegmentsChanged();
      })
      .catch(onError);
  }

  const editText = (index: number, text: string) => update(api.editSegmentText(id, index, text));

  function seek(t: number) {
    const player = audio.current;
    if (!player) return;
    player.currentTime = t;
    setCurrent(t);
  }

  // A seek during play() aborts it, which is expected; anything else means the audio can't play.
  const playFailed = (e: unknown) => {
    if (!(e instanceof DOMException && e.name === "AbortError")) onError(S.audioUnavailable);
  };

  function play(start: number) {
    seek(start);
    audio.current?.play().catch(playFailed);
  }

  function toggle() {
    const player = audio.current;
    if (!player) return;
    if (player.paused) player.play().catch(playFailed);
    else player.pause();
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

  async function deleteAudio() {
    try {
      const updated = await api.deleteAudio(id);
      setPlaying(false);
      setCurrent(0);
      onMetaChanged(updated);
    } catch (e) {
      onError(e);
    }
    setDialog(null);
  }

  async function renameMeeting(title: string) {
    setRenaming(false);
    if (!title.trim() || title === meta.title) return;
    try {
      onMetaChanged(await api.renameMeeting(id, title));
    } catch (e) {
      onError(e);
    }
  }

  return (
    <div className="pane-body">
      <header className="pane-header">
        {renaming ? (
          <InlineInput initial={meta.title} className="title-input" onDone={renameMeeting} />
        ) : (
          <PaneHeader meta={meta} extra={[S.speakerCount(detail.speakers.length)]} />
        )}
        <div className="header-actions">
          <Menu
            summaryClass="btn btn-secondary"
            summary={
              <>
                <Icon name="export" />
                {S.exportMenu}
              </>
            }
          >
            {EXPORTS.map((x) => (
              <button key={x.format} onClick={() => exportAs(x.format, x.ext)}>
                {x.label}
              </button>
            ))}
          </Menu>
          <Menu summaryClass="icon-btn" label={S.moreMenu} summary={<Icon name="more" />}>
            <button onClick={() => setRenaming(true)}>{S.renameMeeting}</button>
            <button
              onClick={() => setDialog("retranscribe")}
              disabled={!meta.can_transcribe || notesBusy}
              title={notesBusy ? S.waitForNotes : undefined}
            >
              {S.transcribeAgain}
            </button>
            {!audioDeleted && <button onClick={() => setDialog("deleteAudio")}>{S.deleteAudio}</button>}
            <button className="danger-item" onClick={() => setDialog("delete")}>
              {S.delete}
            </button>
          </Menu>
        </div>
      </header>
      {meta.error && <p className="muted">{meta.error}</p>}
      {audioDeletionNote && <p className="muted">{audioDeletionNote}</p>}
      {failedClips > 0 && <p className="muted">{S.failedClips(failedClips)}</p>}

      {!audioDeleted && (
        <audio
          ref={audio}
          src={convertFileSrc(detail.audio_path)}
          preload="metadata"
          onTimeUpdate={(e) => setCurrent(e.currentTarget.currentTime)}
          onPlay={() => setPlaying(true)}
          onPause={() => setPlaying(false)}
          onEnded={() => setPlaying(false)}
        />
      )}
      <SpeakerLanes
        speakers={detail.speakers}
        segments={transcript.segments}
        duration={transcript.audio.duration_s}
        current={current}
        playing={playing}
        onToggle={toggle}
        onSeek={seek}
        onRename={(label, name) => update(api.renameSpeaker(id, label, name))}
        unavailable={audioDeletedNote}
      />

      <div className="columns">
        <NotesPanel
          id={id}
          stored={detail.notes}
          speakers={detail.speakers}
          busy={notesBusy}
          onGenerating={setGeneratingNotes}
          onError={onError}
          onChange={(notes) => setDetail((d) => d && { ...d, notes })}
        />
        <section className="transcript" aria-labelledby={titleId}>
          <h2 id={titleId} className="section-title">{S.transcript}</h2>
          <ol className="segments">
            {transcript.segments.map((seg, i) => (
              <SegmentRow
                key={i}
                seg={seg}
                index={i}
                current={i === playingIndex}
                color={colorOf.get(seg.speaker)}
                speakers={detail.speakers}
                canPlay={!audioDeleted}
                onPlay={play}
                onMove={moveSegment}
                onEditText={editText}
              />
            ))}
          </ol>
        </section>
      </div>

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
          <SpeakersSelect value={speakers} onChange={setSpeakers} online={meta.online} />
        </Confirm>
      )}
      {dialog === "deleteAudio" && (
        <Confirm
          title={S.confirmDeleteAudioTitle}
          body={S.confirmDeleteAudioBody}
          confirmLabel={S.deleteAudio}
          danger
          onConfirm={deleteAudio}
          onCancel={() => setDialog(null)}
        />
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

interface RowProps {
  seg: Segment;
  index: number;
  current: boolean;
  color: string | undefined;
  speakers: Speaker[];
  canPlay: boolean;
  onPlay: (start: number) => void;
  onMove: (index: number, speaker: string | null) => void;
  onEditText: (index: number, text: string) => void;
}

// Callbacks are omitted from the comparison: they only use refs, state setters, the meeting id
// (fixed per mount, as App keys the pane on it) and props whose behaviour never changes.
const SegmentRow = memo(
  function SegmentRow({ seg, index, current, color, speakers, canPlay, onPlay, onMove, onEditText }: RowProps) {
    return (
      <li className={current ? "segment current" : "segment"}>
        <button
          className="timestamp"
          title={canPlay ? S.playFrom(formatTimestamp(seg.start)) : undefined}
          onClick={() => onPlay(seg.start)}
          disabled={!canPlay}
        >
          {formatTimestamp(seg.start)}
        </button>
        <div className="segment-body">
          <span className="speaker-line">
            <span className="dot" style={{ background: color }} aria-hidden="true" />
            <select
              className="speaker-select"
              aria-label={S.speakerFor(formatTimestamp(seg.start))}
              value={seg.speaker}
              onChange={(e) => onMove(index, e.target.value === NEW_SPEAKER ? null : e.target.value)}
            >
              {speakers.map((s) => (
                <option key={s.label} value={s.label}>
                  {s.name}
                </option>
              ))}
              <option value={NEW_SPEAKER}>{S.newSpeaker}</option>
            </select>
          </span>
          <div
            key={seg.text}
            className={seg.failed ? "segment-text failed" : "segment-text"}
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
              if (text !== seg.text) onEditText(index, text);
            }}
          >
            {seg.text}
          </div>
        </div>
      </li>
    );
  },
  (a, b) => a.seg === b.seg && a.index === b.index && a.current === b.current && a.color === b.color && a.speakers === b.speakers && a.canPlay === b.canPlay,
);

/** Dropdown on a native <details>; picking an item, Escape or a click outside closes it. */
function Menu({ summary, summaryClass, label, children }: { summary: ReactNode; summaryClass: string; label?: string; children: ReactNode }) {
  const ref = useRef<HTMLDetailsElement>(null);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (!open) return;
    const closeOutside = (e: PointerEvent) => {
      if (!ref.current?.contains(e.target as Node)) ref.current?.removeAttribute("open");
    };
    document.addEventListener("pointerdown", closeOutside);
    return () => document.removeEventListener("pointerdown", closeOutside);
  }, [open]);
  return (
    <details
      className="menu"
      ref={ref}
      onToggle={(e) => setOpen(e.currentTarget.open)}
      onKeyDown={(e) => {
        if (e.key !== "Escape" || !ref.current?.open) return;
        ref.current.removeAttribute("open");
        ref.current.querySelector("summary")?.focus();
      }}
      onClick={(e) => {
        if ((e.target as HTMLElement).tagName === "BUTTON") ref.current?.removeAttribute("open");
      }}
    >
      <summary className={summaryClass} aria-label={label}>
        {summary}
      </summary>
      <div className="menu-items">{children}</div>
    </details>
  );
}
