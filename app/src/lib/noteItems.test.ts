import assert from "node:assert/strict";
import test from "node:test";
import type { Notes } from "../api.ts";
import { addNoteItem } from "./noteItems.ts";

const empty: Notes = { lang: "en", summary: "", decisions: [], action_items: [], topics: [] };

test("adds items to empty notes sections without changing the earlier draft", () => {
  const decision = addNoteItem(empty, { kind: "decision", text: " Ship " });
  const action = addNoteItem(decision, { kind: "action", text: " Send invite " });
  const topic = addNoteItem(action, { kind: "topic", text: " Rollout " });
  const point = addNoteItem(topic, { kind: "point", topicIndex: 0, text: " Call support " });
  assert.deepEqual(point.decisions, ["Ship"]);
  assert.deepEqual(point.action_items, [{ task: "Send invite", assignee: null, due: null }]);
  assert.deepEqual(point.topics, [{ title: "Rollout", points: ["Call support"] }]);
  assert.deepEqual(topic.topics, [{ title: "Rollout", points: [] }]);
  assert.deepEqual(empty.decisions, []);
});

test("skips empty additions and a point whose topic is gone", () => {
  assert.equal(addNoteItem(empty, { kind: "topic", text: " \n " }), empty);
  assert.equal(addNoteItem(empty, { kind: "point", topicIndex: 0, text: "missing topic" }), empty);
});
