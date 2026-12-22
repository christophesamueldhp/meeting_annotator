import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { api, type InboxActionItem, type JobProgress, type Meta } from "../api";
import { formatDuration } from "../format";
import { groupMeetings, timeLabel } from "../lib/groups";
import { shortcutLabel } from "../lib/playback";
import { createMeetingSearch, filterMeetings, parseMeetingQuery, searchableMeetingsKey, type MeetingSearchResult } from "../lib/search";
import { S } from "../strings";
import { Icon, type IconName } from "./Icon";
import { SearchHighlight, SearchResult, StatusText, type Selection } from "./Sidebar";
import "./meetingFinder.css";

interface Common {
  meetings: Meta[];
  onSelect: (selection: Selection) => void;
}

type FinderProps = Common & (
  | { kind: "home"; progress: Record<string, JobProgress>; tasks: InboxActionItem[] | null;
      onRetry: (meeting: Meta) => Promise<void>; onCommands: () => void }
  | { kind: "palette"; commands: { label: string; keywords?: string; icon: IconName; run: () => void; disabled?: boolean }[] }
);

export function CommandPalette({ onDismiss, ...props }: Extract<FinderProps, { kind: "palette" }> & { onDismiss: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const node = dialog.current;
    if (!node) return;
    const previous = document.activeElement;
    if (!node.open) node.showModal();
    node.querySelector("input")?.focus();
    return () => {
      const shouldRestore = !document.activeElement || document.activeElement === document.body || node.contains(document.activeElement);
      node.close();
      if (shouldRestore && previous instanceof HTMLElement && previous.isConnected) {
        previous.focus({ preventScroll: true });
      }
    };
  }, []);
  return <dialog id="commands" className="dialog dialog-wide commands" ref={dialog} aria-label="Search and commands"
    onClose={event => { if (!event.currentTarget.open) onDismiss(); }}>
    <MeetingFinder {...props} />
  </dialog>;
}

export function MeetingFinder(props: FinderProps) {
  const { meetings, onSelect } = props;
  const palette = props.kind === "palette";
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [search] = useState(() => createMeetingSearch(api.searchMeetings));
  const [result, setResult] = useState<MeetingSearchResult | null>(null);
  const term = query.trim();
  const deep = Array.from(term).length >= 2 || term.startsWith("#");
  const meetingsKey = useMemo(() => searchableMeetingsKey(meetings), [meetings]);
  useEffect(() => {
    if (deep) return search.run(term, setResult);
  }, [deep, term, meetingsKey, search]);
  const { tokens } = useMemo(() => parseMeetingQuery(term), [term]);
  const today = new Date().setHours(0, 0, 0, 0);
  const now = useMemo(() => new Date(today), [today]);
  const groups = useMemo(() => groupMeetings(filterMeetings(meetings, term), now), [meetings, term, now]);
  const hits = useMemo(
    () => result?.kind === "matches" ? result.hits.filter(hit => hit.kind !== "title" && hit.kind !== "speaker") : [],
    [result],
  );
  const paletteCommands = palette ? props.commands : undefined;
  const commands = useMemo(() => {
    if (!paletteCommands) return [];
    const words = term.toLowerCase().split(/[\s-]+/);
    return paletteCommands.filter(command => {
      const text = [command.label, command.keywords].join(" ").toLowerCase();
      return words.every(word => text.includes(word));
    });
  }, [paletteCommands, term]);
  const tasks = palette ? null : props.tasks;
  const counts = useMemo(() => {
    const map = new Map<string, number>();
    for (const item of tasks ?? []) map.set(item.meeting_id, (map.get(item.meeting_id) ?? 0) + 1);
    return map;
  }, [tasks]);

  function change(value: string) {
    if (value.trim() !== term) {
      search.invalidate();
      setResult(null);
    }
    setQuery(value);
  }
  function close() {
    input.current?.closest("dialog")?.close();
  }
  function select(selection: Selection) {
    close();
    onSelect(selection);
  }
  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    if (event.nativeEvent.isComposing || event.defaultPrevented) return;
    const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>(".finder-results button:not(:disabled):is(.finder-open,.meeting-search-hit)"));
    const index = buttons.findIndex(button => button === event.target);
    if (index < 0 && event.target !== input.current) return;
    if (event.key === "Escape") {
      event.preventDefault();
      if (palette) close();
      else { change(""); input.current?.focus(); }
    } else if (event.key === "Enter" && index < 0) {
      event.preventDefault();
      buttons[0]?.click();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const next = event.key === "ArrowDown" ? index + 1 : index < 0 ? buttons.length - 1 : index - 1;
      (buttons[next] ?? input.current)?.focus();
    }
  }

  return <div className={palette ? "finder" : "finder pane-body home-finder"} onKeyDown={navigate}>
    {!palette && <header>
      <h1>{S.meetings}</h1>
      <button className="btn btn-quiet compact" onClick={() => select({ kind: "inbox" })}>
        <Icon name="check" />{S.actionInbox}{tasks && <strong aria-label={S.inboxOpenCount(tasks.length)}>{tasks.length}</strong>}
      </button>
    </header>}
    <div className="finder-field">
      <Icon name="search" />
      <input type="search" ref={input} autoFocus={palette} value={query} onChange={event => change(event.target.value)}
        aria-label={palette ? "Search meetings and commands" : S.searchMeetings}
        placeholder={palette ? "Search meetings or run a command…" : "Search meetings, transcripts and notes…"} />
      {palette ? <button className="icon-btn" aria-label="Close commands" onClick={close}><Icon name="close" /></button> :
        <button className="btn btn-quiet compact" aria-keyshortcuts="Meta+K Control+K" onClick={props.onCommands}>
          Commands <kbd>{shortcutLabel("K")}</kbd>
        </button>}
    </div>
    <div className="finder-results">
      {commands.length > 0 && <section><h2>Commands</h2>
        {commands.map(command => <button key={command.label} className="finder-open" disabled={command.disabled}
          onClick={() => { close(); command.run(); }}><Icon name={command.icon} />{command.label}</button>)}
      </section>}
      {groups.map(group => <section key={group.label}><h2>{group.label}</h2>
        {group.items.map(meeting => <div className="finder-row" key={meeting.id}>
          <button className="finder-open" onClick={() => select({ kind: "meeting", id: meeting.id })}>
            <span className="finder-name"><SearchHighlight text={meeting.title} tokens={tokens} />
              {!palette && <RowDetails meeting={meeting} count={counts.get(meeting.id) ?? 0} />}
            </span>
            {meeting.status !== "ready" && <StatusText meta={meeting} progress={palette ? undefined : props.progress[meeting.id]} />}
            <time className="mono">{timeLabel(meeting.created_at, now)}</time>
          </button>
          {!palette && <RowActions meeting={meeting} select={select} retry={props.onRetry} />}
        </div>)}
      </section>)}
      {hits.length > 0 && <section><h2>{S.deepSearchHits}</h2>
        {hits.map((hit, i) => <SearchResult key={i} hit={hit} tokens={tokens} onSelect={() => select({ kind: "hit", hit })} />)}
      </section>}
      {result?.kind === "failed" ? <p role="status">{S.searchFailed}</p> :
        !groups.length && !hits.length && !commands.length && <p role="status">{deep && !result ? S.searchingMeetings : S.noMatchingMeetings}</p>}
    </div>
  </div>;
}

function RowDetails({ meeting, count }: { meeting: Meta; count: number }) {
  const names = Object.values(meeting.speaker_names).filter(Boolean);
  const speakers = meeting.num_speakers ?? new Set(meeting.speaker_strip?.filter(index => index !== null)).size;
  const details = [
    meeting.duration_s > 0 && formatDuration(meeting.duration_s),
    count > 0 && (count === 1 ? "1 open task" : count + " open tasks"),
    names.length ? names.join(", ") : speakers > 0 && (speakers === 1 ? "1 speaker" : speakers + " speakers"),
  ].filter(Boolean).join(" · ");
  return details ? <small title={details}>{details}</small> : null;
}

function RowActions({ meeting, select, retry }: {
  meeting: Meta; select: Common["onSelect"]; retry: (meeting: Meta) => Promise<void>;
}) {
  const [pending, setPending] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  return <>
    {meeting.status === "failed" && <button className="btn btn-secondary compact" disabled={pending || !meeting.can_transcribe}
      onClick={async () => {
        setPending(true);
        try { await retry(meeting); } finally { setPending(false); }
      }}>Retry</button>}
    <div className="finder-actions" onBlur={event => {
      if (!event.currentTarget.contains(event.relatedTarget)) setExpanded(false);
    }} onKeyDown={event => {
      if (event.key === "Escape") { setExpanded(false); trigger.current?.focus(); }
    }}>
      <button className="icon-btn" ref={trigger} aria-label={"Options for " + meeting.title} aria-expanded={expanded}
        onClick={() => { trigger.current?.focus(); setExpanded(!expanded); }}><Icon name="more" /></button>
      {expanded && <div role="group" aria-label="Meeting actions" onMouseDown={event => event.preventDefault()}>
        <button onClick={() => select({ kind: "meeting", id: meeting.id })}>Open meeting</button>
        {meeting.status === "ready" && <button onClick={() => select({ kind: "askMeeting", id: meeting.id })}>Ask this meeting</button>}
        <button onClick={() => select({ kind: "inbox" })}>View action items</button>
      </div>}
    </div>
  </>;
}
