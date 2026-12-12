import assert from "node:assert/strict";
import test from "node:test";
import { PLAYBACK_RATES, playbackRate, transcriptShortcut } from "./playback.ts";

const key = {
  key: " ", metaKey: false, ctrlKey: false, altKey: false, shiftKey: false,
  repeat: false, defaultPrevented: false, isComposing: false,
};

test("recognizes only offered playback rates", () => {
  assert.deepEqual(PLAYBACK_RATES.map(playbackRate), [1, 1.25, 1.5, 2]);
  assert.equal(playbackRate(3), undefined);
  assert.equal(playbackRate(Number.NaN), undefined);
});

test("Space toggles playback only when the key is available to the transcript", () => {
  assert.equal(transcriptShortcut(key, false), "play-pause");
  assert.equal(transcriptShortcut(key, true), undefined);
  for (const modifier of ["repeat", "metaKey", "ctrlKey", "altKey", "shiftKey", "defaultPrevented", "isComposing"]) {
    assert.equal(transcriptShortcut({ ...key, [modifier]: true }, false), undefined);
  }
});

test("Cmd+F and Ctrl+F go to transcript search even when editing", () => {
  assert.equal(transcriptShortcut({ ...key, key: "f", metaKey: true }, true), "search");
  assert.equal(transcriptShortcut({ ...key, key: "F", ctrlKey: true }, false), "search");
  assert.equal(transcriptShortcut({ ...key, key: "f" }, false), undefined);
});
