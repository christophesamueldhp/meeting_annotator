import assert from "node:assert/strict";
import test from "node:test";
import type { Notes } from "../api.ts";
import { addNoteItem, blankNotes, editDecision } from "./noteItems.ts";

const empty = blankNotes("en");

test("adds items to empty notes sections without changing the earlier draft", () => {
  const decision = addNoteItem(empty, { kind: "decision", text: " Ship " });
  const action = addNoteItem(decision, { kind: "action", text: " Send invite " });
  const topic = addNoteItem(action, { kind: "topic", text: " Rollout " });
  const point = addNoteItem(topic, { kind: "point", topicIndex: 0, text: " Call support " });
  assert.equal(point.template, "general");
  assert.equal(point.lang, "en");
  assert.deepEqual(point.decisions, ["Ship"]);
  assert.deepEqual(point.decision_sources, [[]]);
  assert.deepEqual(point.action_items, [{ task: "Send invite", assignee: null, due: null, sources: [] }]);
  assert.deepEqual(point.topics, [{ title: "Rollout", points: ["Call support"], sources: [] }]);
  assert.deepEqual(topic.topics, [{ title: "Rollout", points: [], sources: [] }]);
  assert.deepEqual(empty.decisions, []);
});

test("promoted quotes keep their sources through decision additions, edits and deletions", () => {
  const standup: Notes = { ...empty, template: "standup", decisions: ["First decision"] };
  const second = addNoteItem(standup, { kind: "decision", text: "Start the pilot", sources: [5] });
  const third = addNoteItem(second, { kind: "decision", text: "Expand later", sources: [9] });
  const action = addNoteItem(third, { kind: "action", text: "Send the invite", assignee: "Maya", sources: [8] });
  assert.deepEqual(action.decision_sources, [[], [5], [9]]);
  assert.deepEqual(action.action_items, [{ task: "Send the invite", assignee: "Maya", due: null, sources: [8] }]);
  const renamed = editDecision(action, 1, " Start with three teams ");
  assert.deepEqual(renamed.decisions, ["First decision", "Start with three teams", "Expand later"]);
  assert.deepEqual(renamed.decision_sources, [[], [5], [9]]);
  const deleted = editDecision(renamed, 1, "");
  assert.equal(deleted.template, "standup");
  assert.deepEqual(deleted.decisions, ["First decision", "Expand later"]);
  assert.deepEqual(deleted.decision_sources, [[], [9]]);
});

test("adding a point keeps a topic's existing sources", () => {
  const notes = addNoteItem(empty, { kind: "topic", text: "Rollout", sources: [9] });
  const updated = addNoteItem(notes, { kind: "point", topicIndex: 0, text: "Call support" });
  assert.deepEqual(updated.topics, [{ title: "Rollout", points: ["Call support"], sources: [9] }]);
});
test("skips empty additions and a point whose topic is gone", () => {
  assert.equal(addNoteItem(empty, { kind: "topic", text: " \n " }), empty);
  assert.equal(addNoteItem(empty, { kind: "point", topicIndex: 0, text: "missing topic" }), empty);
});
