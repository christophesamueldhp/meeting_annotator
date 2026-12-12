import { useState } from "react";
import type { JobProgress, Meta, ProcessingInfo, RecordingMode } from "../api";
import { formatDuration } from "../format";
import { groupMeetings, timeLabel } from "../lib/groups";
import { filterMeetings } from "../lib/search";
import { speakerColor, stripRuns, type Strip } from "../lib/timeline";
import { S } from "../strings";
import { Icon } from "./Icon";

interface Props {
  meetings: Meta[];
  selected: string | null;
  recording: boolean;
  starting: boolean;
  mode: RecordingMode;
  progress: Record<string, JobProgress>;
  legacyStrips: Record<string, Strip>;
  markCounts: ReadonlyMap<string, number>;
  provider: ProcessingInfo["provider"] | undefined;
  theme: "light" | "dark";
  onThemeToggle: () => void;
  onSelect: (selection: { id: string; fromDrawer: boolean }) => void;
  onModeChange: (mode: RecordingMode) => void;
  onRecord: () => void;
  onImport: () => void;
  onSettings: () => void;
}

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

export function Sidebar({ meetings, selected, recording, starting, mode, progress, legacyStrips, markCounts, provider, theme, onThemeToggle, onSelect, onModeChange, onRecord, onImport, onSettings }: Props) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<(typeof FILTERS)[number]["value"]>("all");
  const [drawerOpen, setDrawerOpen] = useState(false);
  const hasMarks = meetings.some(({ id }) => (markCounts.get(id) ?? 0) > 0);
  const hasActive = meetings.some(isActive);
  const results = filterMeetings(meetings, query).filter((meeting) => {
    if (filter === "annotated") return (markCounts.get(meeting.id) ?? 0) > 0;
    if (filter === "active") return isActive(meeting);
    return true;
  });
  const now = new Date();

  return (
    <aside className={drawerOpen ? "sidebar drawer-open" : "sidebar"}>
      <div className="brand">
        <span className="brand-symbol"><Icon name="brand" size={20} /></span>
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
      <div id="sidebar-library" className="rail-drawer">
        <div className="rail-tools">
          <div className="rail-library-heading">
            <h2>{S.meetings}</h2>
            <span className="library-count mono" aria-label={`${meetings.length} meetings`}>{meetings.length}</span>
          </div>
          <div className="search-field">
            <Icon name="search" size={15} />
            <input type="search" aria-label={S.searchMeetings} placeholder={S.searchMeetings} value={query}
              onChange={(e) => setQuery(e.currentTarget.value)}
              onKeyDown={(e) => { if (e.key === "Escape") setQuery(""); }}
            />
            {query && <button className="icon-btn small" aria-label={S.clearSearch} onClick={() => setQuery("")}><Icon name="close" size={14} /></button>}
          </div>
          {(hasMarks || hasActive || filter !== "all") && (
            <div className="rail-filters" role="group" aria-label="Filter meetings">
              {FILTERS.filter(({ value }) => value === "all" || value === filter || (value === "annotated" ? hasMarks : hasActive)).map(({ value, label }) => (
                <button key={value} aria-pressed={filter === value} onClick={() => setFilter(value)}>{label}</button>
              ))}
            </div>
          )}
        </div>
        <nav className="groups" aria-label={S.meetings}>
          {results.length === 0 && <p className="no-meetings">{meetings.length === 0 ? S.noMeetings : S.noMatchingMeetings}</p>}
          {groupMeetings(results, now).map((group) => (
            <section key={group.label} className="group">
              <h2>{group.label}</h2>
              {group.items.map((m) => {
                const count = markCounts.get(m.id) ?? 0;
                return (
                  <button key={m.id} className="meeting" aria-current={m.id === selected ? "true" : undefined} onClick={() => {
                    onSelect({ id: m.id, fromDrawer: drawerOpen });
                    setDrawerOpen(false);
                  }}>
                    <span className="meeting-top">
                      <span className="meeting-title">{m.title}</span>
                      {count > 0 && <span className="rail-mark mono" aria-label={S.markCount(count)}><Icon name="mark" size={12} />{count}</span>}
                    </span>
                    <span className="meeting-sub">
                      <span className="meeting-time mono">{timeLabel(m.created_at, now)}</span>
                      <MeetingStrip meta={m} progress={progress[m.id]} strip={m.speaker_strip ?? legacyStrips[m.id]} />
                      <StatusText meta={m} progress={progress[m.id]} />
                    </span>
                  </button>
                );
              })}
            </section>
          ))}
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
