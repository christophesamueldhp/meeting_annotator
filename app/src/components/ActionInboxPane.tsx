import { useMemo, useState } from "react";
import { saveExportFile, type InboxActionItem } from "../api";
import { formatLongDate, formatTimestamp } from "../format";
import { inboxAssignees, inboxGroups, type InboxStatus } from "../lib/inbox";
import { S } from "../strings";
import { Icon } from "./Icon";

const statuses = [
  { value: "open", label: S.inboxOpen },
  { value: "completed", label: S.inboxCompleted },
  { value: "all", label: S.all },
] satisfies { value: InboxStatus; label: string }[];

type SourceTarget =
  | { kind: "notes"; meetingId: string }
  | { kind: "citation"; meetingId: string; segmentIndex: number; timestamp: number };

interface Props {
  items: readonly InboxActionItem[];
  openCount: number;
  loadState: "loading" | "ready" | "failed";
  onRetry: () => void;
  isToggleDisabled: (item: InboxActionItem) => boolean;
  onToggle: (item: InboxActionItem) => void;
  onOpenSource: (target: SourceTarget) => void;
  onExport: (path: string) => Promise<number>;
  onError: (error: unknown) => void;
  onNotice: (message: string) => void;
}

export function ActionInboxPane({
  items, openCount, loadState, onRetry, isToggleDisabled, onToggle, onOpenSource, onExport, onError, onNotice,
}: Props) {
  const [status, setStatus] = useState<InboxStatus>("open");
  const [assignee, setAssignee] = useState("all");
  const [query, setQuery] = useState("");
  const [exporting, setExporting] = useState(false);
  const options = useMemo(() => inboxAssignees(items), [items]);
  const selectedAssignee = options.find(({ value }) => value === assignee)?.value ?? "all";
  const groups = useMemo(() => inboxGroups(items, { status, assignee: selectedAssignee, query }),
    [items, status, selectedAssignee, query]);
  const visibleGroups = [
    { label: S.inboxOpen, items: groups.open },
    { label: S.inboxCompleted, items: groups.completed },
  ].filter((group) => group.items.length > 0);
  const emptyMessage = !items.length ? S.inboxEmpty
    : selectedAssignee !== "all" || query.trim() ? S.inboxNoMatches
    : status === "completed" ? S.inboxNoneCompleted : S.inboxNoneOpen;

  async function exportCalendar() {
    setExporting(true);
    try {
      const path = await saveExportFile({
        defaultPath: "action-items.ics", filters: [{ name: S.exportCalendar, extensions: ["ics"] }],
      });
      if (path) onNotice(S.calendarExported(await onExport(path)));
    } catch (error) {
      onError(error);
    } finally {
      setExporting(false);
    }
  }

  return (
    <div className="pane-body inbox">
      <header className="inbox-header">
        <h1>{S.actionInbox}</h1>
        <div className="inbox-header-actions">
          {loadState === "ready" && (
            <div className="inbox-totals" aria-live="polite">
              <span><b className="mono">{openCount}</b> {S.inboxOpen}</span>
              <span><b className="mono">{items.length - openCount}</b> {S.inboxCompleted}</span>
            </div>
          )}
          <button type="button" className="btn btn-secondary compact"
            disabled={loadState !== "ready" || openCount === 0 || exporting} onClick={() => void exportCalendar()}>
            <Icon name="export" size={14} />{S.inboxExport}
          </button>
        </div>
      </header>

      <div className="inbox-filters">
        <div className="segmented" role="group" aria-label={S.inboxStatus}>
          {statuses.map(({ value, label }) => (
            <button key={value} type="button" aria-pressed={status === value} onClick={() => setStatus(value)}>{label}</button>
          ))}
        </div>
        <select aria-label={S.inboxAssignee} value={selectedAssignee} onChange={(e) => setAssignee(e.currentTarget.value)}>
          {options.map(({ value, label }) => (
            <option key={value} value={value}>{value === "all" ? `${S.inboxAssignee} · ${label}` : label}</option>
          ))}
        </select>
        <div className="transcript-search inbox-search">
          <Icon name="search" size={15} />
          <input type="search" aria-label={S.inboxSearch} placeholder={S.inboxSearch} value={query}
            onChange={(e) => setQuery(e.currentTarget.value)} />
        </div>
      </div>

      {loadState === "loading" ? (
        <p className="inbox-empty" role="status">{S.inboxLoading}</p>
      ) : loadState === "failed" ? (
        <div className="inbox-empty" role="status">
          <p>{S.inboxFailed}</p>
          <button type="button" className="btn btn-secondary" onClick={onRetry}>{S.retry}</button>
        </div>
      ) : visibleGroups.length ? (
        visibleGroups.map((group) => (
          <section className="inbox-group" key={group.label} aria-label={group.label}>
            {status === "all" && <h2>{group.label}</h2>}
            <ul className="inbox-list">
              {group.items.map((item) => (
                <ActionRow key={JSON.stringify([item.meeting_id, item.action_key])} item={item}
                  disabled={isToggleDisabled(item)} onToggle={onToggle} onOpenSource={onOpenSource} />
              ))}
            </ul>
          </section>
        ))
      ) : (
        <p className="inbox-empty" role="status">{emptyMessage}</p>
      )}
    </div>
  );
}

function ActionRow({ item, disabled, onToggle, onOpenSource }: {
  item: InboxActionItem;
  disabled: boolean;
  onToggle: Props["onToggle"];
  onOpenSource: Props["onOpenSource"];
}) {
  const { meeting_id: meetingId, meeting_title: title, segment_index: segmentIndex, timestamp_s: timestamp } = item;
  const assignee = item.assignee?.trim();
  const due = item.due?.trim();
  const citation = segmentIndex !== null && timestamp !== null
    ? { segmentIndex, timestamp, label: formatTimestamp(timestamp) }
    : null;
  return (
    <li className="action-item inbox-row" data-completed={item.completed || undefined}>
      <input type="checkbox" checked={item.completed} disabled={disabled} aria-label={S.completeAction(item.task)}
        onChange={() => onToggle(item)} />
      <div className="inbox-row-body">
        <span className="action-task">{item.task}</span>
        <div className="inbox-source">
          <button type="button" className="inbox-meeting" onClick={() => onOpenSource({ kind: "notes", meetingId })}>
            {title} · {formatLongDate(item.created_at)}
          </button>
          {citation && (
            <button type="button" className="note-citation mono" aria-label={S.openActionCitation(citation.label, title)}
              onClick={() => onOpenSource({ kind: "citation", meetingId, segmentIndex: citation.segmentIndex, timestamp: citation.timestamp })}>
              [{citation.label}]
            </button>
          )}
        </div>
      </div>
      <div className="inbox-row-meta">
        {assignee && <span className="inbox-assignee"><Icon name="people" size={13} />{assignee}</span>}
        {due && <span className="inbox-due"><Icon name="calendar" size={13} />{due}</span>}
      </div>
    </li>
  );
}
