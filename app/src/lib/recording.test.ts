import { test } from "node:test";
import assert from "node:assert/strict";
import { isProblem, reactTo, recordingStartReaction } from "./recording.ts";
import { S } from "../strings.ts";

test("a blocked permission shows its pane and ends the recording", () => {
  assert.deepEqual(reactTo({ kind: "mic_blocked" }), { blocked: "mic", toast: null, stop: true });
  assert.deepEqual(reactTo({ kind: "system_blocked" }), { blocked: "system", toast: null, stop: true });
});

test("a silent microphone only warns; the recording goes on", () => {
  assert.deepEqual(reactTo({ kind: "mic_silent" }), { blocked: null, toast: S.micSilent, stop: false });
});

test("any other problem is shown as it is and ends the recording", () => {
  assert.deepEqual(reactTo({ kind: "other", message: "Microphone error: unplugged" }), {
    blocked: null,
    toast: "Microphone error: unplugged",
    stop: true,
  });
});

test("only the backend's problems count as problems", () => {
  assert.equal(isProblem({ kind: "mic_blocked" }), true);
  assert.equal(isProblem("microphone-permission-denied"), false);
  assert.equal(isProblem(new Error("x")), false);
  assert.equal(isProblem(null), false);
  assert.equal(isProblem({ kind: "other", message: "" }), true);
  assert.equal(isProblem({ kind: "other" }), false);
  assert.equal(isProblem({ kind: "unknown" }), false);
});

test("a recording error during start applies only to the recording that started", () => {
  const errors = [
    { id: "previous", problem: { kind: "other", message: "Disconnected" } },
    { id: "current", problem: { kind: "mic_silent" } },
    { id: "current", problem: { kind: "system_blocked" } },
  ] as const;
  assert.equal(recordingStartReaction("other", [...errors]), null);
  assert.deepEqual(recordingStartReaction("current", [...errors]), { blocked: "system", toast: null, stop: true });
});
