import type { Notes } from "../api";

type NoteItem =
  | { kind: "decision" | "action" | "topic"; text: string }
  | { kind: "point"; topicIndex: number; text: string };

export function addNoteItem(notes: Notes, item: NoteItem): Notes {
  const text = item.text.trim();
  if (!text) return notes;
  switch (item.kind) {
    case "decision":
      return { ...notes, decisions: [...notes.decisions, text] };
    case "action":
      return { ...notes, action_items: [...notes.action_items, { task: text, assignee: null, due: null }] };
    case "topic":
      return { ...notes, topics: [...notes.topics, { title: text, points: [] }] };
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
