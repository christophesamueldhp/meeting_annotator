import assert from "node:assert/strict";
import test from "node:test";
import { annotatorShortcut, PLAYBACK_RATES, playbackRate, transcriptShortcut } from "./playback.ts";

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

test("maps timeline skips, current-segment bookmarks, and auto-follow", () => {
  for (const [pressed, result] of [
    ["ArrowLeft", "skip-back"], ["j", "skip-back"], ["ArrowRight", "skip-forward"],
    ["K", "skip-forward"], ["b", "bookmark"], ["F", "toggle-follow"],
    ["M", undefined], [" ", undefined],
  ]) {
    assert.equal(annotatorShortcut({ ...key, key: pressed }, false), result);
  }
});

test("leaves editors, modifiers, and composing events alone; only skips may repeat", () => {
  assert.equal(annotatorShortcut({ ...key, key: "b" }, true), undefined);
  for (const modifier of ["metaKey", "ctrlKey", "altKey", "shiftKey", "defaultPrevented", "isComposing", "repeat"]) {
    assert.equal(annotatorShortcut({ ...key, key: "f", [modifier]: true }, false), undefined);
  }
  assert.equal(annotatorShortcut({ ...key, key: "j", repeat: true }, false), "skip-back");
});
