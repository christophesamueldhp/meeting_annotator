import assert from "node:assert/strict";
import test from "node:test";
import type { InboxActionItem } from "../api";
import { appendCarryOverChecklist, buildCarryOverChecklist } from "./carryOver.ts";

const action = (fields: Partial<InboxActionItem>): InboxActionItem => ({
  meeting_id: "yesterday", meeting_title: "Product sync", created_at: 100, action_key: "action",
  task: "Review the invite flow", assignee: null, due: null, completed: false, timestamp_s: null,
  segment_index: null, ...fields,
});
const meetingsById = new Map([
  ["yesterday", { tags: ["standup", "product"] }], ["support", { tags: ["client"] }],
]);
const options = { currentMeeting: { id: "today", tags: ["standup", "ops"] }, meetingsById, scratchpad: "" };

test("scopes to shared tags, keeps unrelated items available, and excludes finished and own items", () => {
  const items = [
    action({ meeting_id: "support", meeting_title: "Support call", created_at: 200, task: "Send an update" }),
    action({ assignee: "Maya", due: "Monday" }), action({ meeting_id: "today" }), action({ completed: true }),
  ];
  const matched = buildCarryOverChecklist(items, options);
  assert.deepEqual(matched.matchingTags, ["standup"]);
  assert.equal(matched.showingAll, false);
  assert.equal(matched.canSwitchScope, true);
  assert.equal(matched.count, 2);
  assert.deepEqual(matched.items.map(({ line }) => line), [
    "- [ ] Review the invite flow (Maya, due Monday — from Product sync)",
  ]);
  const all = buildCarryOverChecklist(items, { ...options, viewAll: true });
  assert.deepEqual(all.items.map(({ task }) => task), ["Review the invite flow", "Send an update"]);
  for (const tags of [[], ["unknown"]]) {
    const fallback = buildCarryOverChecklist(items, { ...options, currentMeeting: { id: "today", tags } });
    assert.equal(fallback.showingAll, true);
    assert.equal(fallback.canSwitchScope, false);
    assert.deepEqual(fallback.items.map(({ task }) => task), ["Send an update", "Review the invite flow"]);
  }
});

test("formats optional details on one line and skips duplicate or checked scratchpad lines", () => {
  const items = [
    action({ task: "Check\n next steps", due: "Friday" }), action({ task: "Call Dina", assignee: "Rafi", due: " " }),
    action({ task: "Log feedback" }), action({ task: "Log feedback" }), action({ task: "\n " }),
  ];
  const lines = buildCarryOverChecklist(items, options).items.map(({ line }) => line);
  assert.deepEqual(lines, [
    "- [ ] Check next steps (due Friday — from Product sync)",
    "- [ ] Call Dina (Rafi — from Product sync)",
    "- [ ] Log feedback (from Product sync)",
  ]);
  const previous = `Agenda\r\n* [X] ${lines[0].slice(6)}`;
  const scratchpad = appendCarryOverChecklist(previous, [...lines, lines[1]]);
  assert.equal(scratchpad, `${previous}\n${lines.slice(1).join("\n")}`);
  assert.equal(appendCarryOverChecklist(scratchpad, lines), scratchpad);
  assert.ok(buildCarryOverChecklist(items, { ...options, scratchpad }).items.every(({ inserted }) => inserted));
});
