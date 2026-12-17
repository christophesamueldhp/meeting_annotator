import type { MeetingAnnotations, Notes, NotesLang, Segment, StoredNotes } from "../api";
import { formatTimestamp } from "../format.ts";

type NoteItem =
  | { kind: "decision" | "topic"; text: string; sources?: number[] }
  | { kind: "action"; text: string; sources?: number[]; assignee?: string }
  | { kind: "point"; topicIndex: number; text: string };

type ActionChange = { kind: "edit" } | { kind: "remove"; index: number };

export type NotesEdit = (notes: Notes) => Notes;

export interface ActionNotesSave {
  notes: Notes;
  previousActions: Notes["action_items"];
  change: ActionChange;
  onSaved: (stored: StoredNotes) => void;
}

export type NotesEditOptions = { kind: "action"; change: ActionChange } | { kind: "notice"; message: string };

export function blankNotes(lang: NotesLang): Notes {
  return { lang, template: "general", summary: "", decisions: [], decision_sources: [], action_items: [], topics: [] };
}

export function keyedActions<T extends { task: string }>(items: readonly T[]) {
  const occurrences = new Map<string, number>();
  return items.map((item) => {
    const occurrence = occurrences.get(item.task) ?? 0;
    occurrences.set(item.task, occurrence + 1);
    return { item, key: JSON.stringify([item.task, occurrence]) };
  });
}

export function remapCompletedActions({ previousActions, nextActions, change, completedActions }: {
  previousActions: readonly Notes["action_items"][number][];
  nextActions: readonly Notes["action_items"][number][];
  change: ActionChange;
  completedActions: MeetingAnnotations["completedActions"];
}): string[] {
  const previous = keyedActions(previousActions);
  const completed = new Set(completedActions);
  const next = keyedActions(nextActions).flatMap(({ key }, index) => {
    const oldIndex = change.kind === "remove" && index >= change.index ? index + 1 : index;
    const oldKey = previous[oldIndex]?.key;
    return oldKey !== undefined && completed.has(oldKey) ? [key] : [];
  });
  return next.length === completedActions.length && next.every((key, index) => key === completedActions[index])
    ? completedActions : next;
}

export function remapCollapsedTopics(collapsed: ReadonlySet<number>, removedIndex: number): Set<number> {
  return new Set(Array.from(collapsed).filter((index) => index !== removedIndex)
    .map((index) => index > removedIndex ? index - 1 : index));
}

export function addNoteItem(notes: Notes, item: NoteItem): Notes {
  const text = item.text.trim();
  if (!text) return notes;
  switch (item.kind) {
    case "decision":
      return {
        ...notes,
        decisions: [...notes.decisions, text],
        decision_sources: [...notes.decisions.map((_, i) => notes.decision_sources[i] ?? []), item.sources ?? []],
      };
    case "action":
      return {
        ...notes,
        action_items: [...notes.action_items, { task: text, assignee: item.assignee ?? null, due: null, sources: item.sources ?? [] }],
      };
    case "topic":
      return { ...notes, topics: [...notes.topics, { title: text, points: [], sources: item.sources ?? [] }] };
    case "point":
      if (!notes.topics[item.topicIndex]) return notes;
      return {
        ...notes,
        topics: notes.topics.map((topic, index) =>
          index === item.topicIndex ? { ...topic, points: [...topic.points, text] } : topic,
        ),
      };
  }
}

export function editDecision(notes: Notes, index: number, text: string): Notes {
  if (notes.decisions[index] === undefined) return notes;
  const decision = text.trim();
  if (decision) {
    return { ...notes, decisions: notes.decisions.map((item, i) => i === index ? decision : item) };
  }
  return {
    ...notes,
    decisions: notes.decisions.filter((_, i) => i !== index),
    decision_sources: notes.decision_sources.filter((_, i) => i !== index),
  };
}

export function noteCitations(sources: readonly number[], segments: readonly Segment[]) {
  return [...new Set(sources)].flatMap((index) => {
    const segment = segments[index];
    if (!Number.isSafeInteger(index) || !segment || segment.failed || !segment.text.trim() ||
        !Number.isFinite(segment.start) || segment.start < 0) return [];
    return [{ index, timestamp: `[${formatTimestamp(segment.start)}]` }];
  });
}
