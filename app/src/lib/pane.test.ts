import { test } from "node:test";
import assert from "node:assert/strict";
import { choosePane } from "./pane.ts";

const base = { micBlocked: false, systemBlocked: false, recordingId: null };
const meeting = (status: string) => ({ id: "1", status }) as Parameters<typeof choosePane>[0]["meta"];

test("each status has its pane", () => {
  const panes = ["recording", "recovered", "queued", "transcribing", "ready", "failed", "cancelled"].map((status) =>
    choosePane({ ...base, meta: meeting(status) }),
  );
  assert.deepEqual(panes, ["recording-elsewhere", "status", "progress", "progress", "transcript", "status", "status"]);
});

test("nothing selected shows the empty pane", () => {
  assert.equal(choosePane({ ...base, meta: undefined }), "empty");
});

test("a blocked permission is shown before anything else, the microphone first", () => {
  const meta = meeting("ready");
  assert.equal(choosePane({ ...base, meta, systemBlocked: true }), "system-blocked");
  assert.equal(choosePane({ ...base, meta, micBlocked: true, systemBlocked: true }), "mic-blocked");
  assert.equal(choosePane({ ...base, meta: undefined, micBlocked: true }), "mic-blocked");
});

test("the recording this window started shows its controls whatever the stored status says", () => {
  assert.equal(choosePane({ ...base, meta: meeting("recording"), recordingId: "1" }), "recording");
  assert.equal(choosePane({ ...base, meta: meeting("ready"), recordingId: "1" }), "recording");
  assert.equal(choosePane({ ...base, meta: meeting("recording"), recordingId: "2" }), "recording-elsewhere");
});
