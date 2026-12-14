import assert from "node:assert/strict";
import test from "node:test";
import type { InboxActionItem } from "../api.ts";
import { inboxAssignees, inboxGroups } from "./inbox.ts";
import { keyedActions } from "./noteItems.ts";

const action = {
  meeting_id: "pilot", meeting_title: "Pilot review", created_at: 20, action_key: '["Send report",0]',
  task: "Send report", assignee: "Saya", due: "Friday", completed: false,
  timestamp_s: 84.5, segment_index: 3,
} satisfies InboxActionItem;
const review = { ...action, task: "Review copy", assignee: "Maya", due: null };
const support = {
  ...action, meeting_id: "support", meeting_title: "Support handoff", created_at: 10,
  task: "Update support guide", assignee: null, completed: true,
};

test("filters by status, assignee and text from multiple fields", () => {
  const items = [action, review, support];
  assert.deepEqual(inboxGroups(items, { status: "open", assignee: "assignee:saya", query: "  REPORT FriDay pilot " }), {
    open: [action], completed: [],
  });
  assert.deepEqual(inboxGroups(items, { status: "open", assignee: "all", query: "  maya  " }).open, [review]);
  assert.deepEqual(inboxGroups(items, { status: "completed", assignee: "unassigned", query: "handoff update" }).completed, [support]);
  assert.deepEqual(inboxGroups(items, { status: "completed", assignee: "all", query: "send" }).completed, []);
});

test("groups open and completed items and keeps meeting and action order", () => {
  const old = { ...support, completed: false };
  const done = { ...review, completed: true };
  assert.deepEqual(inboxGroups([old, action, support, done, review], { status: "all", assignee: "all", query: "" }), {
    open: [action, review, old], completed: [done, support],
  });
});

test("puts Saya first, deduplicates assignees and offers Unassigned when present", () => {
  assert.deepEqual(inboxAssignees([review, { ...review, assignee: "  maya " }, support, action, { ...action, assignee: "   " }]), [
    { value: "all", label: "All" }, { value: "assignee:saya", label: "Saya" },
    { value: "assignee:maya", label: "Maya" }, { value: "unassigned", label: "Unassigned" },
  ]);
  assert.deepEqual(inboxAssignees([review]), [{ value: "all", label: "All" }, { value: "assignee:maya", label: "Maya" }]);
});

test("shares compact completion keys with Notes, including duplicate tasks", () => {
  const task = 'Send "résumé"\n🦀';
  const items = [{ task }, { task: "Review" }, { task }];
  assert.deepEqual(keyedActions(items).map(({ key }) => key), [
    '["Send \\"résumé\\"\\n🦀",0]', '["Review",0]', '["Send \\"résumé\\"\\n🦀",1]',
  ]);
});
