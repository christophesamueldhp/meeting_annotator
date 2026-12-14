import type { InboxActionItem } from "../api";
import { S } from "../strings.ts";

export type InboxStatus = "open" | "completed" | "all";
type AssigneeFilter = "all" | "unassigned" | `assignee:${string}`;

const fold = (text: string) => text.trim().normalize().toLowerCase();

function assigneeFilter(name: string | null): AssigneeFilter {
  const key = fold(name ?? "");
  return key ? `assignee:${key}` : "unassigned";
}

export function inboxAssignees(items: readonly InboxActionItem[]) {
  const names = new Map<AssigneeFilter, string>();
  for (const { assignee } of items) {
    const key = assigneeFilter(assignee);
    if (assignee && key !== "unassigned" && !names.has(key)) names.set(key, assignee.trim());
  }
  const owner = assigneeFilter(S.owner);
  const options: { value: AssigneeFilter; label: string }[] = [{ value: "all", label: S.all }];
  if (names.delete(owner)) options.push({ value: owner, label: S.owner });
  for (const [value, label] of [...names].sort((a, b) => a[1].localeCompare(b[1]))) {
    options.push({ value, label });
  }
  if (items.some(({ assignee }) => assigneeFilter(assignee) === "unassigned")) {
    options.push({ value: "unassigned", label: S.inboxUnassigned });
  }
  return options;
}

export function inboxGroups(
  items: readonly InboxActionItem[],
  { status, assignee, query }: { status: InboxStatus; assignee: AssigneeFilter; query: string },
) {
  const tokens = fold(query).split(/\s+/u).filter(Boolean);
  const groups: Record<Exclude<InboxStatus, "all">, InboxActionItem[]> = { open: [], completed: [] };
  for (const item of items) {
    const group = item.completed ? "completed" : "open";
    if (status !== "all" && status !== group) continue;
    if (assignee !== "all" && assignee !== assigneeFilter(item.assignee)) continue;
    const fields = [item.task, item.assignee ?? "", item.due ?? "", item.meeting_title].map(fold);
    if (tokens.every((token) => fields.some((field) => field.includes(token)))) groups[group].push(item);
  }
  for (const group of Object.values(groups)) group.sort((a, b) => b.created_at - a.created_at);
  return groups;
}
