import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { api, type JobProgress, type Meta, type ProcessingInfo, type RecordingMode, type SearchHit } from "../api";
import { formatDuration, formatTimestamp } from "../format";
import { groupMeetings, timeLabel } from "../lib/groups";
import { createMeetingSearch, filterMeetings, highlightSnippet, parseMeetingQuery, type MeetingSearchResult } from "../lib/search";
import { matchesMeetingTags } from "../lib/tags";
import { speakerColor, stripRuns, type Strip } from "../lib/timeline";
import { S } from "../strings";
import { BrandMark } from "./BrandMark";
import { Icon } from "./Icon";

interface Props {
  meetings: Meta[];
  tags: readonly string[];
  selected: string | null;
  inboxOpen: boolean;
  askOpen: boolean;
  openActionCount: number | null;
  recording: boolean;
  starting: boolean;
  mode: RecordingMode;
  progress: Record<string, JobProgress>;
  legacyStrips: Record<string, Strip>;
  markCounts: ReadonlyMap<string, number>;
  provider: ProcessingInfo["provider"] | undefined;
  theme: "light" | "dark";
  onThemeToggle: () => void;
  onSelect: (selection: Selection) => void;
  onModeChange: (mode: RecordingMode) => void;
  onRecord: () => void;
  onImport: () => void;
  onSettings: () => void;
}

type Selection =
  | { kind: "inbox" }
  | { kind: "ask" }
  | { kind: "meeting"; id: string; fromDrawer: boolean }
  | { kind: "hit"; hit: SearchHit };

const MODES = [
  { mode: "in-person", label: S.inPerson, icon: "mic" },
  { mode: "online", label: S.online, icon: "online" },
] satisfies { mode: RecordingMode; label: string; icon: "mic" | "online" }[];

const FILTERS = [
  { value: "all", label: S.all },
  { value: "annotated", label: S.annotated },
  { value: "active", label: S.active },
] satisfies { value: "all" | "annotated" | "active"; label: string }[];

const isActive = (m: Meta) => m.status === "recording" || m.status === "queued" || m.status === "transcribing";

export function Sidebar({ meetings, tags, selected, inboxOpen, askOpen, openActionCount, recording, starting, mode, progress, legacyStrips, markCounts, provider, theme, onThemeToggle, onSelect, onModeChange, onRecord, onImport, onSettings }: Props) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<(typeof FILTERS)[number]["value"]>("all");
  const [tagFilter, setTagFilter] = useState<string | null>(null);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [searchResult, setSearchResult] = useState<MeetingSearchResult | null>(null);
  const [meetingSearch] = useState(() => createMeetingSearch(api.searchMeetings));
  const searchInput = useRef<HTMLInputElement>(null);
  const searchResults = useRef<HTMLElement>(null);
  const term = query.trim();
  const searchable = Array.from(term).length >= 2 || term.startsWith("#");
  const { tokens } = parseMeetingQuery(term);
  const activeTag = tagFilter && tags.includes(tagFilter) ? tagFilter : null;
  const searchTerm = activeTag ? `tag:${activeTag} ${term}` : term;

  useEffect(() => {
    if (searchable) return meetingSearch.run(searchTerm, setSearchResult);
  }, [meetingSearch, searchable, searchTerm, meetings]);

  useEffect(() => {
    function focusSearch(event: globalThis.KeyboardEvent) {
      const input = searchInput.current;
      if (!input || input.closest("[inert]") || document.querySelector("dialog[open]")) return;
      if (event.defaultPrevented || event.isComposing || event.altKey || event.shiftKey
        || (!event.metaKey && !event.ctrlKey) || event.key.toLowerCase() !== "k") return;
      event.preventDefault();
      setDrawerOpen(true);
      requestAnimationFrame(() => {
        input.focus();
        input.select();
      });
    }
    window.addEventListener("keydown", focusSearch);
    return () => window.removeEventListener("keydown", focusSearch);
  }, []);

  function updateQuery(next: string) {
    if (next.trim() !== term) {
      meetingSearch.invalidate();
      setSearchResult(null);
    }
    setQuery(next);
  }

  function clearSearch() {
    updateQuery("");
    searchInput.current?.focus();
  }

  function navigateSearch(event: KeyboardEvent<HTMLDivElement>) {
    const buttons = Array.from(searchResults.current?.querySelectorAll<HTMLButtonElement>("button.meeting") ?? []);
    const index = buttons.findIndex((button) => button === event.target);
    const fromSearch = event.target === searchInput.current;
    if ((!fromSearch && index < 0) || event.nativeEvent.isComposing) return;
    if (event.key === "Escape" && query) {
      event.preventDefault();
      clearSearch();
    } else if (buttons.length && event.key === "ArrowDown") {
      event.preventDefault();
      buttons[(index + 1) % buttons.length]?.focus();
    } else if (buttons.length && event.key === "ArrowUp") {
      event.preventDefault();
      if (index === 0) searchInput.current?.focus();
      else buttons[index < 0 ? buttons.length - 1 : index - 1]?.focus();
    } else if (fromSearch && term && event.key === "Enter") {
      event.preventDefault();
      buttons[0]?.click();
    }
  }

  const hasMarks = meetings.some(({ id }) => (markCounts.get(id) ?? 0) > 0);
  const hasActive = meetings.some(isActive);
  const allowed = meetings.filter((meeting) => {
    if (activeTag && !matchesMeetingTags(meeting.tags, [activeTag])) return false;
    if (filter === "annotated") return (markCounts.get(meeting.id) ?? 0) > 0;
    if (filter === "active") return isActive(meeting);
    return true;
  });
  const results = filterMeetings(allowed, term);
  const allowedIds = new Set(allowed.map(({ id }) => id));
  const hits = searchable && searchResult?.kind === "matches" ? searchResult.hits.filter(
    (hit) => hit.kind !== "title" && hit.kind !== "speaker" && allowedIds.has(hit.meeting_id),
  ) : [];
  const now = new Date();

  return (
    <aside className={drawerOpen ? "sidebar drawer-open" : "sidebar"}>
      <div className="brand">
        <BrandMark size={32} />
        <strong>Meeting Annotator</strong>
        <button
          type="button"
          className="import-btn drawer-toggle"
          aria-expanded={drawerOpen}
          aria-controls="sidebar-library"
          onClick={() => setDrawerOpen((open) => !open)}
        >
          <Icon name={drawerOpen ? "close" : "lanes"} size={14} />
          {S.meetings}
        </button>
      </div>
      <div className="sidebar-actions">
        <button className="record-btn" onClick={onRecord} disabled={recording || starting}>
          <span className={recording ? "rec-dot" : undefined}>
            {!recording && <Icon name="record" size={16} />}
          </span>
          {recording ? S.recording : S.record}
        </button>
        <div className="segmented" role="group" aria-label={S.recordingMode}>
          {MODES.map((m) => (
            <button key={m.mode} aria-pressed={mode === m.mode} disabled={recording || starting} onClick={() => onModeChange(m.mode)}>
              <Icon name={m.icon} size={14} />{m.label}
            </button>
          ))}
        </div>
        <button className="import-btn rail-import" aria-label={S.importFile} title={S.importFile} onClick={onImport}>
          <Icon name="import" /><span>{S.importFile}</span>
        </button>
      </div>
      <div id="sidebar-library" className="rail-drawer" onKeyDown={navigateSearch}>
        <div className="rail-workspaces">
          <button className="meeting rail-inbox" type="button" aria-current={inboxOpen ? "page" : undefined} onClick={() => {
            setDrawerOpen(false);
            onSelect({ kind: "inbox" });
          }}>
            <Icon name="check" />
            <span>{S.actionInbox}</span>
            {openActionCount !== null && (
              <span className="library-count mono" aria-label={S.inboxOpenCount(openActionCount)}>{openActionCount}</span>
            )}
          </button>
          <button className="meeting rail-inbox" type="button" aria-current={askOpen ? "page" : undefined} onClick={() => {
            setDrawerOpen(false);
            onSelect({ kind: "ask" });
          }}>
            <Icon name="help" />
            <span>{S.askMeetings}</span>
          </button>
        </div>
        <div className="rail-tools">
          <div className="rail-library-heading">
            <h2>{S.meetings}</h2>
            <span className="library-count mono" aria-label={`${meetings.length} meetings`}>{meetings.length}</span>
          </div>
          <div className="search-field">
            <Icon name="search" size={15} />
            <input ref={searchInput} type="search" aria-label={S.searchMeetings} placeholder={S.searchMeetings}
              aria-keyshortcuts="Meta+K Control+K" value={query} onChange={(e) => updateQuery(e.currentTarget.value)}
            />
            {query && <button className="icon-btn small" aria-label={S.clearSearch} onClick={clearSearch}><Icon name="close" size={14} /></button>}
          </div>
          {(hasMarks || hasActive || filter !== "all") && (
            <div className="rail-filters" role="group" aria-label="Filter meetings">
              {FILTERS.filter(({ value }) => value === "all" || value === filter || (value === "annotated" ? hasMarks : hasActive)).map(({ value, label }) => (
                <button key={value} aria-pressed={filter === value} onClick={() => setFilter(value)}>{label}</button>
              ))}
            </div>
          )}
          {tags.length > 0 && (
            <div className="tag-row rail-tag-filters" role="group" aria-label={S.filterMeetingTags}>
              {tags.map((tag) => (
                <button key={tag} type="button" className="series-chip" title={`#${tag}`} aria-pressed={activeTag === tag}
                  onClick={() => {
                    meetingSearch.invalidate();
                    setSearchResult(null);
                    setTagFilter(activeTag === tag ? null : tag);
                  }}><span className="series-chip-text">#{tag}</span></button>
              ))}
            </div>
          )}
        </div>
        <nav className="groups" aria-label={S.meetings} ref={searchResults}>
          {groupMeetings(results, now).map((group) => (
            <section key={group.label} className="group">
              <h2>{group.label}</h2>
              {group.items.map((m) => {
                const count = markCounts.get(m.id) ?? 0;
                return (
                  <button key={m.id} className="meeting" aria-current={m.id === selected ? "true" : undefined} onClick={() => {
                    onSelect({ kind: "meeting", id: m.id, fromDrawer: drawerOpen });
                    setDrawerOpen(false);
                  }}>
                    <span className="meeting-top">
                      <span className="meeting-title"><SearchHighlight text={m.title} tokens={tokens} /></span>
                      {count > 0 && <span className="rail-mark mono" aria-label={S.markCount(count)}><Icon name="mark" size={12} />{count}</span>}
                    </span>
                    <span className="meeting-sub">
                      <span className="meeting-time mono">{timeLabel(m.created_at, now)}</span>
                      <MeetingStrip meta={m} progress={progress[m.id]} strip={m.speaker_strip ?? legacyStrips[m.id]} />
                      <StatusText meta={m} progress={progress[m.id]} />
                    </span>
                    {m.tags.length > 0 && (
                      <span className="meeting-tags" title={m.tags.map((tag) => `#${tag}`).join(", ")}>
                        {m.tags.slice(0, 2).map((tag) => <span className="series-chip" key={tag}>#{tag}</span>)}
                        {m.tags.length > 2 && <span className="series-chip tag-more">+{m.tags.length - 2}</span>}
                      </span>
                    )}
                  </button>
                );
              })}
            </section>
          ))}
          {hits.length > 0 && (
            <section className="group" aria-label={S.deepSearchHits}>
              <h2>{S.deepSearchHits}</h2>
              {hits.map((hit, index) => (
                <SearchResult key={hit.meeting_id + ":" + hit.kind + ":" + index} hit={hit} tokens={tokens}
                  onSelect={() => {
                    setDrawerOpen(false);
                    onSelect({ kind: "hit", hit });
                  }} />
              ))}
            </section>
          )}
          {searchable && searchResult?.kind === "failed" ? (
            <p className="no-meetings" role="status">{S.searchFailed}</p>
          ) : results.length === 0 && hits.length === 0 && (
            <p className="no-meetings" role="status">
              {meetings.length === 0 ? S.noMeetings : searchable && searchResult === null ? S.searchingMeetings : S.noMatchingMeetings}
            </p>
          )}
        </nav>
        <div className="rail-footer">
          <button className="import-btn settings-btn" onClick={onSettings}>
            <Icon name="settings" />{S.settings}
            {provider && <span className="provider-badge">{provider}</span>}
          </button>
          <button
            type="button"
            className="import-btn theme-btn"
            aria-label={theme === "dark" ? S.switchToLight : S.switchToDark}
            title={theme === "dark" ? S.switchToLight : S.switchToDark}
            onClick={onThemeToggle}
          >
            <Icon name={theme === "dark" ? "sun" : "moon"} size={15} />
          </button>
        </div>
      </div>
    </aside>
  );
}

function SearchHighlight({ text, tokens }: { text: string; tokens: readonly string[] }) {
  if (!tokens.length) return text;
  return highlightSnippet(text, tokens).map((piece, index) =>
    piece.match ? <mark key={index}>{piece.text}</mark> : piece.text,
  );
}

function SearchResult({ hit, tokens, onSelect }: { hit: SearchHit; tokens: readonly string[]; onSelect: () => void }) {
  return (
    <button type="button" className="meeting meeting-search-hit" onClick={onSelect}>
      <span className="meeting-title">{hit.meeting_title}</span>
      <span className="meeting-search-meta">
        <span className="meeting-search-kind">{S.searchKinds[hit.kind]}</span>
        {hit.speaker && <span className="meeting-search-speaker"><SearchHighlight text={hit.speaker} tokens={tokens} /></span>}
        {hit.timestamp_s !== null && <span className="mono">[{formatTimestamp(hit.timestamp_s)}]</span>}
      </span>
      <span className="meeting-search-snippet"><SearchHighlight text={hit.snippet} tokens={tokens} /></span>
    </button>
  );
}

const percent = (p: JobProgress | undefined) => (p && p.total > 0 ? Math.max(0, Math.min(100, Math.round((100 * p.done) / p.total))) : null);

function MeetingStrip({ meta, progress, strip }: { meta: Meta; progress: JobProgress | undefined; strip: Strip | undefined }) {
  const processed = percent(progress);
  const parts = meta.status === "ready" && strip
    ? stripRuns(strip).map((r) => ({ width: r.width, color: r.index === null ? "transparent" : speakerColor(r.index) }))
    : meta.status === "transcribing" && processed !== null ? [{ width: processed, color: "var(--rail-focus)" }] : [];
  if (parts.length === 0) return null;
  return (
    <span className="strip" aria-hidden="true">
      {parts.map((p, i) => <span key={i} style={{ width: `${p.width}%`, background: p.color }} />)}
    </span>
  );
}

function StatusText({ meta, progress }: { meta: Meta; progress: JobProgress | undefined }) {
  switch (meta.status) {
    case "ready":
      return <span className="meeting-status mono">{meta.duration_s > 0 ? formatDuration(meta.duration_s) : ""}</span>;
    case "transcribing": {
      const p = percent(progress);
      return <span className={p === null ? "meeting-status pending" : "meeting-status pending mono"} aria-label={p === null ? S.transcribing : `${S.transcribing} ${p}%`}>{p === null ? S.transcribing : `${p}%`}</span>;
    }
    case "recording":
      return <span className="meeting-status live"><span className="dot" />{S.pills.recording}</span>;
    case "failed":
      return <span className="meeting-status alert"><Icon name="alert" size={12} />{S.pills.failed}</span>;
    case "queued":
      return <span className="meeting-status pending">{S.pills.queued}</span>;
    case "recovered":
      return <span className="meeting-status recovered">{S.pills.recovered}</span>;
    case "cancelled":
      return <span className="meeting-status">{S.pills.cancelled}</span>;
    default: {
      const _exhaustive: never = meta.status;
      return _exhaustive;
    }
  }
}
