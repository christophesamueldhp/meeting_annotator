import type { InboxActionItem, Meta } from "../api";

export interface CarryOverSources {
  openItems: readonly InboxActionItem[];
  meetingsById: ReadonlyMap<string, Pick<Meta, "tags">>;
}

interface CarryOverOptions {
  currentMeeting: Pick<Meta, "id" | "tags">;
  meetingsById: CarryOverSources["meetingsById"];
  scratchpad: string;
  viewAll?: boolean;
}

const inline = (value: string | null) => (value ?? "").replace(/\s+/gu, " ").trim();

function checklistKey(line: string): string {
  return inline(line).replace(/^[-*+] \[[ xX]\] /u, "- [ ] ");
}

export function buildCarryOverChecklist(openItems: readonly InboxActionItem[], options: CarryOverOptions) {
  const { currentMeeting, meetingsById, scratchpad, viewAll } = options;
  const existing = new Set(scratchpad.split("\n").map(checklistKey));
  const items = openItems
    .filter((item) => !item.completed && item.meeting_id !== currentMeeting.id && inline(item.task))
    .map((item) => {
      const sourceTags = meetingsById.get(item.meeting_id)?.tags ?? [];
      const sharedTags = currentMeeting.tags.filter((tag) => sourceTags.includes(tag));
      const task = inline(item.task);
      const assignee = inline(item.assignee);
      const due = inline(item.due);
      const source = `from ${inline(item.meeting_title)}`;
      const details = [assignee, due && `due ${due}`].filter(Boolean).join(", ");
      const context = details ? `${details} — ${source}` : source;
      const line = `- [ ] ${task} (${context})`;
      return { task, context, line, sharedTags, inserted: existing.has(line), createdAt: item.created_at };
    })
    .sort((a, b) => Number(b.sharedTags.length > 0) - Number(a.sharedTags.length > 0) || b.createdAt - a.createdAt);

  const seen = new Set<string>();
  const ordered = items.filter(({ line }) => {
    if (seen.has(line)) return false;
    seen.add(line);
    return true;
  });
  const matches = ordered.filter((item) => item.sharedTags.length > 0);
  const matchingTags = currentMeeting.tags.filter((tag) => matches.some((item) => item.sharedTags.includes(tag)));
  const showingAll = Boolean(viewAll) || matches.length === 0;
  return {
    items: showingAll ? ordered : matches,
    count: ordered.length,
    matchingTags,
    showingAll,
    canSwitchScope: matches.length > 0 && matches.length < ordered.length,
  };
}

export function appendCarryOverChecklist(scratchpad: string, lines: readonly string[]): string {
  const existing = new Set(scratchpad.split("\n").map(checklistKey));
  const missing = [...new Set(lines)].filter((line) => !existing.has(line));
  if (!missing.length) return scratchpad;
  const separator = scratchpad && !scratchpad.endsWith("\n") ? "\n" : "";
  return scratchpad + separator + missing.join("\n");
}
