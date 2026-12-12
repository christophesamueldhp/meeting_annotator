import { memo, useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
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
  type StoredNotes,
} from "../api";
import { formatLongDate, formatTimestamp } from "../format";
import { createLatestRequest } from "../lib/latestRequest";
import { copyMarkdown, transcriptToMarkdown } from "../lib/markdown";
import { playbackRate, transcriptShortcut, type PlaybackRate } from "../lib/playback";
import { notesSaves } from "../lib/saveQueue";
import { stepMatch, transcriptMatches } from "../lib/search";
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
const EMPTY_SEGMENTS: Segment[] = [];

interface Props {
  meta: Meta;
  settings: Settings | null;
  onError: (e: unknown) => void;
  onNotice: (message: string) => void;
  onTranscribe: (numSpeakers: number | null) => void;
  onDelete: () => void;
  onMetaChanged: (meta: Meta) => void;
}

export function TranscriptPane({ meta, settings, onError, onNotice, onTranscribe, onDelete, onMetaChanged }: Props) {
  const [detail, setDetail] = useState<MeetingDetail | null>(null);
  const [dialog, setDialog] = useState<"retranscribe" | "deleteAudio" | "delete" | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [speakers, setSpeakers] = useState<number | null>(meta.num_speakers);
  const [current, setCurrent] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [rate, setRate] = useState<PlaybackRate>(1);
  const [query, setQuery] = useState("");
  const [matchPosition, setMatchPosition] = useState(0);
  const [generatingNotes, setGeneratingNotes] = useState(false);
  const audio = useRef<HTMLAudioElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const segmentList = useRef<HTMLOListElement>(null);
  const detailRequests = useRef(createLatestRequest());
  const notesRevision = useRef(0);
  const titleId = useId();

  function showDetail(next: MeetingDetail, notesAtRequest: number) {
    setDetail((previous) => previous && notesAtRequest !== notesRevision.current
      ? { ...next, notes: previous.notes }
      : next);
  }

  async function refreshDetail() {
    const isCurrent = detailRequests.current.start();
    const notesAtRequest = notesRevision.current;
    try {
      await notesSaves.settled(meta.id);
      if (!isCurrent()) return;
      const next = await api.getMeeting(meta.id);
      if (!isCurrent()) return;
      showDetail(next, notesAtRequest);
    } catch (error) {
      if (isCurrent()) onError(error);
    }
  }

  useEffect(() => {
    refreshDetail();
    return () => detailRequests.current.invalidate();
  }, [meta, settings]);
  useEvent(events.notesDone, (doneId) => {
    if (doneId === meta.id) refreshDetail();
  });

  function updateNotes(notes: StoredNotes) {
    notesRevision.current += 1;
    setDetail((previous) => previous && { ...previous, notes });
  }

  const transcript = detail?.transcript;
  const segments = transcript?.segments ?? EMPTY_SEGMENTS;
  const matches = useMemo(() => transcriptMatches(segments, query), [segments, query]);
  const matchedSegments = useMemo(() => new Set(matches), [matches]);
  const position = Math.min(matchPosition, matches.length - 1);
  const activeMatch = matches[position];

  useEffect(() => {
    if (activeMatch !== undefined) {
      segmentList.current?.children[activeMatch]?.scrollIntoView({ block: "nearest" });
    }
  }, [activeMatch, query]);

  const playFailed = useCallback((e: unknown) => {
    if (!(e instanceof DOMException && e.name === "AbortError")) onError(S.audioUnavailable);
  }, [onError]);

  const toggle = useCallback(() => {
    const player = audio.current;
    if (!player) return;
    if (player.paused) player.play().catch(playFailed);
    else player.pause();
  }, [playFailed]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector('[aria-modal="true"]')) return;
      const target = e.target;
      const blocked = target instanceof HTMLElement &&
        (target.isContentEditable || target.closest("input, textarea, select, button, summary") !== null);
      switch (transcriptShortcut(e, blocked)) {
        case "search":
          if (search.current) {
            e.preventDefault();
            search.current.focus();
            search.current.select();
          }
          break;
        case "play-pause":
          if (audio.current) {
            e.preventDefault();
            toggle();
          }
          break;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [toggle]);

  if (detail?.transcript_error) {
    return (
      <StatusPane meta={meta} transcriptError={detail.transcript_error} onTranscribe={onTranscribe} onDelete={onDelete} />
    );
  }
  if (!detail || !transcript) return null;
  const id = meta.id;
  const audioDeletedNote = meta.audio_deleted_at !== null ? S.audioDeleted(formatLongDate(meta.audio_deleted_at)) : undefined;
  const audioDeleted = audioDeletedNote !== undefined;
  const audioDeletionNote =
    audioDeleted || detail.audio_deletion_at === null
      ? null
      : detail.audio_deletion_at <= Date.now() / 1000
        ? S.audioDeletedSoon
        : S.audioKeptUntil(formatLongDate(detail.audio_deletion_at));
  const colorOf = new Map(detail.speakers.map((s, i) => [s.label, speakerColor(i)]));
  const playingIndex = current > 0 || playing ? currentIndex(transcript.segments, current) : -1;
  const failedClips = transcript.segments.filter((s) => s.failed).length;
  const notesBusy = generatingNotes || detail.notes_busy;

  function update(request: Promise<MeetingDetail>) {
    const notesAtRequest = notesRevision.current;
    return request.then((next) => showDetail(next, notesAtRequest)).catch(onError);
  }

  const moveSegment = (index: number, speaker: string | null) => update(api.moveSegment(id, index, speaker));

  const editText = (index: number, text: string) => update(api.editSegmentText(id, index, text));

  function seek(t: number) {
    const player = audio.current;
    if (!player) return;
    player.currentTime = t;
    setCurrent(t);
  }

  function play(start: number) {
    seek(start);
    audio.current?.play().catch(playFailed);
  }

  function changeRate(next: PlaybackRate) {
    if (audio.current) {
      audio.current.playbackRate = next;
      setRate(next);
    }
  }

  async function copyTranscript() {
    try {
      await copyMarkdown(transcriptToMarkdown({ title: meta.title, segments, speakers: detail?.speakers ?? [] }));
      onNotice(S.transcriptCopied);
    } catch {
      onNotice(S.copyFailed);
    }
  }

  function changeQuery(next: string) {
    setQuery(next);
    setMatchPosition(0);
  }

  function navigateMatches(direction: 1 | -1) {
    setMatchPosition((previous) => stepMatch(previous, matches.length, direction));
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
          onLoadedMetadata={(e) => { e.currentTarget.playbackRate = rate; }}
          onRateChange={(e) => {
            const next = playbackRate(e.currentTarget.playbackRate);
            if (next !== undefined) setRate(next);
          }}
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
        rate={rate}
        onToggle={toggle}
        onSeek={seek}
        onRateChange={changeRate}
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
          onNotice={onNotice}
          onChange={updateNotes}
        />
        <section className="transcript" aria-labelledby={titleId}>
          <div className="transcript-tools">
            <div className="section-head">
              <h2 id={titleId} className="section-title">{S.transcript}</h2>
              <button className="btn btn-secondary compact" onClick={copyTranscript}>{S.copyTranscript}</button>
            </div>
            <div className="transcript-search" role="search" aria-label={S.searchTranscript}>
              <input
                ref={search}
                className="search-input"
                type="search"
                aria-label={S.searchTranscript}
                placeholder={S.searchTranscript}
                value={query}
                onChange={(e) => changeQuery(e.currentTarget.value)}
                onKeyDown={(e) => {
                  if (e.nativeEvent.isComposing) return;
                  if (e.key === "Enter") {
                    e.preventDefault();
                    navigateMatches(e.shiftKey ? -1 : 1);
                  } else if (e.key === "Escape" && query) {
                    e.preventDefault();
                    e.stopPropagation();
                    changeQuery("");
                  }
                }}
              />
              {query.trim() && (
                <span className="match-count" role="status">
                  {matches.length === 0 ? S.noMatches : S.matchPosition(position + 1, matches.length)}
                </span>
              )}
              <button className="icon-btn small" aria-label={S.previousMatch} title={S.previousMatch} disabled={matches.length < 2} onClick={() => navigateMatches(-1)}>
                <Icon name="up" />
              </button>
              <button className="icon-btn small" aria-label={S.nextMatch} title={S.nextMatch} disabled={matches.length < 2} onClick={() => navigateMatches(1)}>
                <Icon name="down" />
              </button>
            </div>
          </div>
          <ol className="segments" ref={segmentList}>
            {transcript.segments.map((seg, i) => (
              <SegmentRow
                key={i}
                seg={seg}
                index={i}
                current={i === playingIndex}
                match={i === activeMatch ? "active" : matchedSegments.has(i) ? "match" : undefined}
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
  match: "active" | "match" | undefined;
  color: string | undefined;
  speakers: Speaker[];
  canPlay: boolean;
  onPlay: (start: number) => void;
  onMove: (index: number, speaker: string | null) => void;
  onEditText: (index: number, text: string) => void;
}

const SegmentRow = memo(
  function SegmentRow({ seg, index, current, match, color, speakers, canPlay, onPlay, onMove, onEditText }: RowProps) {
    const className = ["segment", current && "current", match && "search-match", match === "active" && "active"]
      .filter(Boolean)
      .join(" ");
    return (
      <li className={className}>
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
                e.preventDefault();
                if (!e.shiftKey) e.currentTarget.blur();
              } else if (e.key === "Escape") {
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
  (a, b) => a.seg === b.seg && a.index === b.index && a.current === b.current && a.match === b.match &&
    a.color === b.color && a.speakers === b.speakers && a.canPlay === b.canPlay,
);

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
