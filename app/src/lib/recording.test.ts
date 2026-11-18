import { test } from "node:test";
import assert from "node:assert/strict";
import { isProblem, reactTo } from "./recording.ts";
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
});
