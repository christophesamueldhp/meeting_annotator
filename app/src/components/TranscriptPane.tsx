import { memo, useCallback, useEffect, useEffectEvent, useId, useMemo, useRef, useState, type ReactNode } from "react";
import {
  api,
  audioSource,
  events,
  saveExportFile,
  type ExportFormat,
  type MeetingDetail,
  type Meta,
  type Notes,
  type Segment,
  type Settings,
  type Speaker,
  type StoredNotes,
} from "../api";
import { formatLongDate, formatTimestamp } from "../format";
import {
  allAnnotationTimes, filterSegments, nearestSegmentIndex, removeLiveMarker, setSegmentBookmarkNote,
  setSegmentBookmarkTag, toggleActionCompleted, toggleSegmentBookmark, type AnnotationTag,
  type AnnotationTime, type MeetingAnnotations, type SegmentBookmark,
} from "../lib/annotations";
import { createLatestRequest } from "../lib/latestRequest";
import { copyMarkdown, transcriptToMarkdown } from "../lib/markdown";
import { annotatorShortcut, isEditingTarget, playbackRate, SEEK_STEP_S, shortcutTargetBlocked, transcriptShortcut, type PlaybackRate } from "../lib/playback";
import { notesSaves } from "../lib/saveQueue";
import { stepMatch, transcriptMatches } from "../lib/search";
import { currentIndex, meetingLength, speakerColor } from "../lib/timeline";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { MarkerList, TagPicker } from "./AnnotationControls";
import { BrandMark } from "./BrandMark";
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
const REVIEW_PANELS: readonly ["transcript", "notes"] = ["transcript", "notes"];

interface Props {
  meta: Meta;
  settings: Settings | null;
  annotations: MeetingAnnotations;
  onAnnotationsChange: (edit: (data: MeetingAnnotations) => MeetingAnnotations) => void;
  onError: (e: unknown) => void;
  onNotice: (message: string) => void;
  onTranscribe: (numSpeakers: number | null) => void;
  onDelete: () => void;
  onMetaChanged: (meta: Meta) => void;
}

export function TranscriptPane({ meta, settings, annotations, onAnnotationsChange, onError, onNotice, onTranscribe, onDelete, onMetaChanged }: Props) {
  const [detail, setDetail] = useState<MeetingDetail | null>(null);
  const [compactPanel, setCompactPanel] = useState<(typeof REVIEW_PANELS)[number]>("transcript");
  const [liveMarkersOpen, setLiveMarkersOpen] = useState(false);
  const [speakerFilter, setSpeakerFilter] = useState<string | null>(null);
  const [onlyBookmarked, setOnlyBookmarked] = useState(false);
  const [autoFollow, setAutoFollow] = useState(true);
  const [jump, setJump] = useState<{ index: number; mark: AnnotationTime } | null>(null);
  const [dialog, setDialog] = useState<"retranscribe" | "deleteAudio" | "delete" | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [speakers, setSpeakers] = useState<number | null>(meta.num_speakers);
  const [current, setCurrent] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [rate, setRate] = useState<PlaybackRate>(1);
  const [query, setQuery] = useState("");
  const [matchPosition, setMatchPosition] = useState(0);
  const [generatingNotes, setGeneratingNotes] = useState(false);
  const [notesDraft, setNotesDraft] = useState<Notes | null>(null);
  const pendingNotes = useRef<Notes | null>(null);
  const audio = useRef<HTMLAudioElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const segmentList = useRef<HTMLOListElement>(null);
  const detailRequests = useRef(createLatestRequest());
  const notesRevision = useRef(0);
  const reviewId = useId();
  const panelIds = { transcript: `${reviewId}-transcript`, notes: `${reviewId}-notes` };
  const liveMarkersId = `${reviewId}-live-markers`;
  const titleId = `${panelIds.transcript}-heading`;
  const id = meta.id;

  const showDetail = useCallback((next: MeetingDetail, notesAtRequest: number) => {
    setDetail((previous) => previous && notesAtRequest !== notesRevision.current
      ? { ...next, notes: previous.notes }
      : next);
  }, []);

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

  const updateNotes = useCallback((notes: StoredNotes) => {
    notesRevision.current += 1;
    setDetail((previous) => previous && { ...previous, notes });
  }, []);

  const transcript = detail?.transcript;
  const segments = transcript?.segments ?? EMPTY_SEGMENTS;
  const visible = useMemo(() => filterSegments(segments, { speaker: speakerFilter, onlyBookmarked, bookmarks: annotations.bookmarks }),
    [segments, speakerFilter, onlyBookmarked, annotations.bookmarks]);
  const bookmarks = useMemo(() => new Map(annotations.bookmarks.map((item) => [item.segmentIndex, item])), [annotations.bookmarks]);
  const marks = useMemo(() => allAnnotationTimes(annotations), [annotations]);
  const matches = useMemo(() => transcriptMatches(visible.map(({ segment }) => segment), query)
    .map((index) => visible[index].index), [visible, query]);
  const matchedSegments = useMemo(() => new Set(matches), [matches]);
  const position = Math.min(matchPosition, matches.length - 1);
  const activeMatch = matches[position];
  const playingIndex = currentIndex(segments, current);
  const filtered = speakerFilter !== null || onlyBookmarked;
  const notesBusy = generatingNotes || (detail?.notes_busy ?? false);

  function scrollSegment(index: number, smooth: boolean) {
    if (index < 0) return;
    const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    segmentList.current?.querySelector(`[data-segment-index="${index}"]`)
      ?.scrollIntoView({ block: "nearest", behavior: smooth && !reducedMotion ? "smooth" : "instant" });
  }

  useEffect(() => {
    if (activeMatch !== undefined) scrollSegment(activeMatch, false);
  }, [activeMatch, query]);

  useEffect(() => {
    if (autoFollow && playing) scrollSegment(playingIndex, true);
  }, [autoFollow, playing, playingIndex, filtered, speakerFilter, onlyBookmarked]);

  useEffect(() => {
    if (jump) scrollSegment(jump.index, true);
  }, [jump]);

  const playFailed = useCallback((e: unknown) => {
    if (!(e instanceof DOMException && e.name === "AbortError")) onError(S.audioUnavailable);
  }, [onError]);

  const toggle = useCallback(() => {
    const player = audio.current;
    if (!player) return;
    if (player.paused) player.play().catch(playFailed);
    else player.pause();
  }, [playFailed]);

  const seek = useCallback((time: number) => {
    const t = Math.max(0, Math.min(meetingLength(segments, transcript?.audio.duration_s ?? 0), time));
    if (audio.current) audio.current.currentTime = t;
    setCurrent(t);
  }, [segments, transcript?.audio.duration_s]);

  const toggleBookmark = useCallback((index: number) => {
    const segment = segments[index];
    if (segment) onAnnotationsChange((data) => toggleSegmentBookmark(data, index, segment.start));
  }, [segments, onAnnotationsChange]);

  const updateTag = useCallback((index: number, tag: AnnotationTag) => {
    onAnnotationsChange((data) => setSegmentBookmarkTag(data, index, tag));
  }, [onAnnotationsChange]);

  const updateMarginNote = useCallback((index: number, note: string) => {
    onAnnotationsChange((data) => setSegmentBookmarkNote(data, index, note));
  }, [onAnnotationsChange]);

  const update = useCallback((request: Promise<MeetingDetail>) => {
    const notesAtRequest = notesRevision.current;
    return request.then((next) => showDetail(next, notesAtRequest)).catch(onError);
  }, [showDetail, onError]);

  const moveSegment = useCallback((index: number, speaker: string | null) => update(api.moveSegment(id, index, speaker)), [id, update]);
  const editText = useCallback((index: number, text: string) => update(api.editSegmentText(id, index, text)), [id, update]);

  const play = useCallback((start: number) => {
    seek(start);
    audio.current?.play().catch(playFailed);
  }, [playFailed, seek]);

  const saveNotes = useCallback((edit: (notes: Notes) => Notes, notice?: string) => {
    if (notesBusy) return;
    const previous = pendingNotes.current ?? detail?.notes?.notes ?? {
      lang: settings?.asr_lang === "en" ? "en" : "id",
      summary: "", decisions: [], action_items: [], topics: [],
    };
    const notes = edit(previous);
    if (notes === previous) return;
    pendingNotes.current = notes;
    setNotesDraft(notes);
    void notesSaves.enqueue(id, async () => {
      try {
        updateNotes(await api.saveNotes(id, notes));
        if (notice) onNotice(notice);
      } catch (error) {
        onError(error);
      } finally {
        if (pendingNotes.current === notes) {
          pendingNotes.current = null;
          setNotesDraft(null);
        }
      }
    });
  }, [detail?.notes, settings?.asr_lang, id, notesBusy, onError, onNotice, updateNotes]);

  const promote = useCallback((index: number, text: string, kind: "decision" | "action") => {
    const segment = segments[index];
    const quote = text.trim();
    if (!segment || !quote) return;
    if (kind === "decision") {
      saveNotes((notes) => ({ ...notes, decisions: [...notes.decisions, quote] }), S.decisionAdded);
    } else {
      const assignee = detail?.speakers.find((speaker) => speaker.label === segment.speaker)?.name ?? segment.speaker;
      saveNotes((notes) => ({ ...notes, action_items: [...notes.action_items, { task: quote, assignee, due: null }] }), S.actionAdded);
    }
  }, [detail?.speakers, saveNotes, segments]);

  function clearFilters() {
    setSpeakerFilter(null);
    setOnlyBookmarked(false);
    setMatchPosition(0);
  }

  function jumpToMark(mark: AnnotationTime) {
    const bookmarked = mark.kind === "bookmark" ? segments[mark.segmentIndex] : undefined;
    const index = mark.kind === "bookmark" && bookmarked?.start === mark.start
      ? mark.segmentIndex : nearestSegmentIndex(segments, mark.time);
    if (!visible.some((row) => row.index === index)) clearFilters();
    setCompactPanel("transcript");
    seek(mark.time);
    setJump({ index, mark });
  }

  const markIndex = jump && Math.abs(jump.mark.time - current) < 1
    ? marks.findIndex((mark) => mark.kind === "live"
      ? jump.mark.kind === "live" && mark.id === jump.mark.id
      : jump.mark.kind === "bookmark" && mark.segmentIndex === jump.mark.segmentIndex)
    : -1;
  const highlightedIndex = !playing && markIndex >= 0 ? jump?.index : playingIndex;

  const handleShortcut = useEffectEvent((e: KeyboardEvent) => {
    if (document.querySelector("dialog[open]")) return;
    const blocked = shortcutTargetBlocked(e.target);
    const shortcut = transcriptShortcut(e, blocked);
    if (shortcut === "search" && search.current) {
      e.preventDefault();
      setCompactPanel("transcript");
      requestAnimationFrame(() => {
        search.current?.focus();
        search.current?.select();
      });
      return;
    }
    if (shortcut === "play-pause" && audio.current) {
      e.preventDefault();
      toggle();
      return;
    }
    const action = annotatorShortcut(e, isEditingTarget(e.target));
    switch (action) {
      case "skip-back":
      case "skip-forward":
        if (!audio.current) return;
        seek(current + (action === "skip-back" ? -SEEK_STEP_S : SEEK_STEP_S));
        break;
      case "bookmark":
        toggleBookmark(playingIndex >= 0 ? playingIndex : visible[0]?.index ?? -1);
        break;
      case "toggle-follow":
        setAutoFollow((follow) => !follow);
        break;
      case undefined:
        return;
      default: {
        const _exhaustive: never = action;
        return _exhaustive;
      }
    }
    e.preventDefault();
  });
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => handleShortcut(event);
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  if (detail?.transcript_error) {
    return (
      <StatusPane meta={meta} transcriptError={detail.transcript_error} onTranscribe={onTranscribe} onDelete={onDelete} />
    );
  }
  if (!detail || !transcript) {
    return (
      <div className="pane-body">
        <PaneHeader meta={meta} />
        <p className="muted status-line" role="status"><BrandMark size={18} active />Loading transcript…</p>
      </div>
    );
  }
  const audioDeletedNote = meta.audio_deleted_at !== null ? S.audioDeleted(formatLongDate(meta.audio_deleted_at)) : undefined;
  const audioDeleted = audioDeletedNote !== undefined;
  const audioDeletionNote =
    audioDeleted || detail.audio_deletion_at === null
      ? null
      : detail.audio_deletion_at <= Date.now() / 1000
        ? S.audioDeletedSoon
        : S.audioKeptUntil(formatLongDate(detail.audio_deletion_at));
  const colorOf = new Map(detail.speakers.map((s, i) => [s.label, speakerColor(i)]));
  const failedClips = transcript.segments.filter((s) => s.failed).length;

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
    try {
      const path = await saveExportFile({ defaultPath: `${fileName}.${ext}`, filters: [{ name: format, extensions: [ext] }] });
      if (!path) return;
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
    <div className="pane-body review-workspace">
      <header className="pane-header">
        {renaming ? (
          <InlineInput initial={meta.title} label={S.renameMeeting} className="title-input" onDone={renameMeeting} />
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
                <Icon name="down" size={13} />
              </>
            }
          >
            {EXPORTS.map((x) => (
              <button key={x.format} onClick={() => exportAs(x.format, x.ext)}>
                {x.label}
              </button>
            ))}
          </Menu>
          <Menu summaryClass="icon-btn" label={S.shortcuts} summary={<Icon name="help" />}>
            <div className="shortcuts">
              <h2>{S.shortcuts}</h2>
              <dl>
                <div><dt><kbd>Space</kbd></dt><dd>Play or pause</dd></div>
                <div><dt><kbd>⌘F</kbd> <kbd>Ctrl+F</kbd></dt><dd>{S.searchTranscript}</dd></div>
                <div><dt><kbd>← / →</kbd> <kbd>J / K</kbd></dt><dd>Skip 5 seconds</dd></div>
                <div><dt><kbd>B</kbd></dt><dd>Bookmark current segment</dd></div>
                <div><dt><kbd>F</kbd></dt><dd>Toggle auto-follow</dd></div>
              </dl>
            </div>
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
      {(meta.error || audioDeletionNote || failedClips > 0) && (
        <div className="review-notices">
          {meta.error && <p><Icon name="alert" size={14} />{meta.error}</p>}
          {audioDeletionNote && <p><Icon name="clock" size={14} />{audioDeletionNote}</p>}
          {failedClips > 0 && <p><Icon name="alert" size={14} />{S.failedClips(failedClips)}</p>}
        </div>
      )}

      {!audioDeleted && (
        <audio
          ref={audio}
          src={audioSource(detail.audio_path)}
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
        marks={marks}
        markIndex={markIndex}
        speakerFilter={speakerFilter}
        autoFollow={autoFollow}
        onJump={jumpToMark}
        onSpeakerFilter={(label) => {
          setCompactPanel("transcript");
          setSpeakerFilter((currentSpeaker) => currentSpeaker === label ? null : label);
          setMatchPosition(0);
        }}
        onFollowChange={() => setAutoFollow((follow) => !follow)}
        onToggle={toggle}
        onSeek={seek}
        onRateChange={changeRate}
        onRename={(label, name) => update(api.renameSpeaker(id, label, name))}
        unavailable={audioDeletedNote}
      />

      <div className="review-panel-controls">
        <div className="segmented workspace-switch" role="group" aria-label={S.reviewPanels}>
          {REVIEW_PANELS.map((panel) => (
            <button key={panel} type="button" aria-pressed={compactPanel === panel} aria-controls={panelIds[panel]}
              onClick={() => setCompactPanel(panel)}>{S[panel]}</button>
          ))}
        </div>
        {annotations.liveMarkers.length > 0 && (
          <button type="button" className="btn btn-mark compact" aria-expanded={liveMarkersOpen} aria-controls={liveMarkersId}
            onClick={() => setLiveMarkersOpen((open) => !open)}>
            <Icon name="flag" size={14} />{S.liveMarkers}<span className="mono">{annotations.liveMarkers.length}</span>
            <Icon name={liveMarkersOpen ? "up" : "down"} size={13} />
          </button>
        )}
      </div>
      {annotations.liveMarkers.length > 0 && (
        <section className="live-marker-banner" id={liveMarkersId} aria-label={S.liveMarkers} data-compact-open={liveMarkersOpen || undefined}>
          <h2><Icon name="flag" size={15} />{S.liveMarkers}</h2>
          <MarkerList markers={annotations.liveMarkers} onJump={(mark) => jumpToMark({ ...mark, kind: "live" })}
            onRemove={(id) => onAnnotationsChange((data) => removeLiveMarker(data, id))} />
        </section>
      )}

      <div className="columns" data-panel={compactPanel}>
        <NotesPanel
          panelId={panelIds.notes}
          id={id}
          stored={detail.notes}
          draft={notesDraft ?? detail.notes?.notes ?? null}
          saving={notesDraft !== null}
          initialLang={settings?.asr_lang === "en" ? "en" : "id"}
          completedActions={annotations.completedActions}
          onActionToggle={(key) => onAnnotationsChange((data) => toggleActionCompleted(data, key))}
          onSave={saveNotes}
          speakers={detail.speakers}
          busy={notesBusy}
          onGenerating={setGeneratingNotes}
          onError={onError}
          onNotice={onNotice}
          onChange={updateNotes}
        />
        <section className="transcript" id={panelIds.transcript} aria-labelledby={titleId}>
          <div className="transcript-tools">
            <div className="section-head">
              <div className="transcript-heading">
                <h2 id={titleId} className="section-title">{S.transcript}</h2>
                <span className="segment-count mono">{S.showingSegments(visible.length, segments.length)}</span>
              </div>
              <button className="btn btn-secondary compact" onClick={copyTranscript}><Icon name="copy" size={14} />{S.copyTranscript}</button>
            </div>
            <div className="transcript-filters" role="group" aria-label="Filter transcript">
              <button className="filter-btn" aria-pressed={!filtered} onClick={clearFilters}>{S.all}</button>
              <button className="filter-btn" aria-pressed={onlyBookmarked} onClick={() => {
                setOnlyBookmarked((active) => !active);
                setMatchPosition(0);
              }}><Icon name="mark" size={13} />{S.bookmarked(annotations.bookmarks.length)}</button>
              {speakerFilter !== null && (
                <button className="filter-btn speaker-filter" aria-label={S.clearSpeaker} onClick={() => { setSpeakerFilter(null); setMatchPosition(0); }}>
                  <span className="dot" style={{ background: colorOf.get(speakerFilter) }} />
                  {detail.speakers.find((speaker) => speaker.label === speakerFilter)?.name ?? speakerFilter}
                  <Icon name="close" size={13} />
                </button>
              )}
              {filtered && <button className="link clear-filters" onClick={clearFilters}>{S.clearFilters}</button>}
            </div>
            <div className="transcript-search" role="search" aria-label={S.searchTranscript}>
              <Icon name="search" size={15} />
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
              {!query && <kbd aria-hidden="true">⌘F</kbd>}
              {query.trim() && (
                <span className={matches.length > 0 ? "match-count mono" : "match-count"} role="status">
                  {matches.length === 0 ? S.noMatches : S.matchPosition(position + 1, matches.length)}
                </span>
              )}
              {query && <button className="icon-btn small" aria-label={S.clearSearch} title={S.clearSearch} onClick={() => {
                changeQuery("");
                search.current?.focus();
              }}><Icon name="close" size={14} /></button>}
              <button className="icon-btn small" aria-label={S.previousMatch} title={S.previousMatch} disabled={matches.length < 2} onClick={() => navigateMatches(-1)}>
                <Icon name="up" />
              </button>
              <button className="icon-btn small" aria-label={S.nextMatch} title={S.nextMatch} disabled={matches.length < 2} onClick={() => navigateMatches(1)}>
                <Icon name="down" />
              </button>
            </div>
          </div>
          <div className="transcript-results">
            {visible.length === 0 && <p className="transcript-empty muted">{S.noMatchingSegments}</p>}
            <ol className="segments" ref={segmentList}>
              {visible.map(({ segment: seg, index: i }) => (
                <SegmentRow
                  key={i}
                  seg={seg}
                  index={i}
                  current={i === highlightedIndex && (playing || current > 0 || markIndex >= 0)}
                  playing={playing && i === playingIndex}
                  match={i === activeMatch ? "active" : matchedSegments.has(i) ? "match" : undefined}
                  query={matchedSegments.has(i) ? query : ""}
                  color={colorOf.get(seg.speaker)}
                  speakers={detail.speakers}
                  canPlay={!audioDeleted}
                  onPlay={play}
                  onMove={moveSegment}
                  onEditText={editText}
                  bookmark={bookmarks.get(i)}
                  onBookmark={toggleBookmark}
                  onTag={updateTag}
                  onNote={updateMarginNote}
                  onPromote={promote}
                  notesBusy={notesBusy}
                />
              ))}
            </ol>
          </div>
        </section>
      </div>

      {dialog === "retranscribe" && (
        <Confirm
          title={S.confirmRetranscribeTitle}
          body={S.confirmRetranscribeBody}
          confirmLabel={S.transcribeAgain}
          onConfirm={async () => {
            await notesSaves.settled(id);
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
  playing: boolean;
  match: "active" | "match" | undefined;
  query: string;
  color: string | undefined;
  speakers: Speaker[];
  canPlay: boolean;
  onPlay: (start: number) => void;
  onMove: (index: number, speaker: string | null) => void;
  onEditText: (index: number, text: string) => void;
  bookmark: SegmentBookmark | undefined;
  onBookmark: (index: number) => void;
  onTag: (index: number, tag: AnnotationTag) => void;
  onNote: (index: number, note: string) => void;
  onPromote: (index: number, text: string, kind: "decision" | "action") => void;
  notesBusy: boolean;
}

const SegmentRow = memo(function SegmentRow({ seg, index, current, playing, match, query, color, speakers, canPlay, onPlay, onMove, onEditText, bookmark, onBookmark, onTag, onNote, onPromote, notesBusy }: RowProps) {
  const edited = useRef<{ original: string; text: string } | null>(null);
  const [editing, setEditing] = useState(false);
  const [editingAnnotation, setEditingAnnotation] = useState(false);
  const quote = () => edited.current?.original === seg.text ? edited.current.text : seg.text;
    const className = ["segment", current && "current", match && "search-match", match === "active" && "active"]
      .filter(Boolean)
      .join(" ");
    return (
      <li className={className} data-segment-index={index} data-bookmarked={bookmark !== undefined || undefined}>
        <button
          className="timestamp mono"
          title={canPlay ? S.playFrom(formatTimestamp(seg.start)) : undefined}
          aria-label={canPlay ? S.playFrom(formatTimestamp(seg.start)) : undefined}
          onClick={() => onPlay(seg.start)}
          disabled={!canPlay}
        >
          {playing && <span className="playing-indicator"><i /><i /><i /></span>}
          {formatTimestamp(seg.start)}
        </button>
        <div className="segment-body">
          <div className="segment-heading">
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
            {bookmark && (
              <button
                type="button"
                className="annotation-badge annotation-badge-btn"
                aria-expanded={editingAnnotation}
                title={S.editAnnotation}
                onClick={() => setEditingAnnotation((open) => !open)}
              >
                <Icon name="mark" size={12} />
                {S.annotationTags[bookmark.tag]}
              </button>
            )}
          </div>
          <div
            key={seg.text}
            className={seg.failed ? "segment-text failed" : "segment-text"}
            contentEditable="plaintext-only"
            role="textbox"
            aria-label={`Transcript at ${formatTimestamp(seg.start)}`}
            suppressContentEditableWarning
            spellCheck={false}
            onFocus={() => setEditing(true)}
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
              setEditing(false);
              if (text !== seg.text) {
                edited.current = { original: seg.text, text };
                onEditText(index, text);
              }
            }}
          >
              {match && !editing ? <HighlightedText text={seg.text} query={query} match={match} /> : seg.text}
          </div>
          {bookmark && !editingAnnotation && bookmark.note.trim() !== "" && (
            <button
              type="button"
              className="margin-note-preview"
              title={S.editAnnotation}
              onClick={() => setEditingAnnotation(true)}
            >
              <Icon name="edit" size={12} />
              <span>{bookmark.note}</span>
            </button>
          )}
          <div className={editingAnnotation ? "quick-annotate visible" : "quick-annotate"}>
            <button
              className="annotation-action"
              aria-pressed={bookmark !== undefined}
              title={bookmark ? S.removeBookmark : S.bookmark}
              onClick={() => {
                if (bookmark) {
                  setEditingAnnotation(false);
                } else {
                  setEditingAnnotation(true);
                }
                onBookmark(index);
              }}
            >
              <Icon name="mark" size={14} />{bookmark ? S.removeBookmark : S.bookmark}
            </button>
            {bookmark && (
              <button
                type="button"
                className="annotation-action"
                aria-expanded={editingAnnotation}
                onClick={() => setEditingAnnotation((open) => !open)}
              >
                <Icon name="edit" size={13} />{editingAnnotation ? S.doneEditing : S.editAnnotation}
              </button>
            )}
            <button className="annotation-action" aria-label={S.promoteDecision} title={S.promoteDecision} disabled={notesBusy || !seg.text.trim()}
              onClick={() => onPromote(index, quote(), "decision")}><Icon name="arrow" size={13} />Decision</button>
            <button className="annotation-action" aria-label={S.promoteAction} title={S.promoteAction} disabled={notesBusy || !seg.text.trim()}
              onClick={() => onPromote(index, quote(), "action")}><Icon name="arrow" size={13} />Action</button>
          </div>
          {bookmark && editingAnnotation && (
            <div className="bookmark-details">
              <TagPicker selected={bookmark.tag} onSelect={(tag) => onTag(index, tag)} />
              <input className="margin-note" aria-label={S.marginNote} placeholder={S.marginNote}
                value={bookmark.note} onChange={(e) => onNote(index, e.currentTarget.value)} />
            </div>
          )}
        </div>
      </li>
    );
});

function HighlightedText({ text, query, match }: { text: string; query: string; match: "active" | "match" }) {
  const className = match === "active" ? "match-text active" : "match-text";
  const needle = query.trim().replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const matches = [...text.matchAll(new RegExp(needle, "giu"))];
  if (!matches.length) return <mark className={className}>{text}</mark>;
  let from = 0;
  return (
    <>
      {matches.map(({ 0: value, index }) => {
        const start = from;
        from = index + value.length;
        return <span key={index}>{text.slice(start, index)}<mark className={className}>{value}</mark></span>;
      })}
      {text.slice(from)}
    </>
  );
}

function Menu({ summary, summaryClass, label, children }: { summary: ReactNode; summaryClass: string; label?: string; children: ReactNode }) {
  const ref = useRef<HTMLDetailsElement>(null);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (!open) return;
    const closeOutside = (e: PointerEvent) => {
      if (e.target instanceof Node && !ref.current?.contains(e.target)) ref.current?.removeAttribute("open");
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
        if (e.target instanceof Element && e.target.closest("button")) {
          ref.current?.removeAttribute("open");
          ref.current?.querySelector("summary")?.focus();
        }
      }}
    >
      <summary className={summaryClass} aria-label={label}>
        {summary}
      </summary>
      <div className="menu-items">{children}</div>
    </details>
  );
}
