import assert from "node:assert/strict";
import test from "node:test";
import {
  annotatorShortcut, createPlaybackStore, isApplePlatform, PLAYBACK_RATES, playbackRate,
  shortcutLabel, shortcutTargetBlocked, transcriptShortcut,
} from "./playback.ts";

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
  const shortcuts = [
    ["ArrowLeft", "skip-back"], ["j", "skip-back"], ["ArrowRight", "skip-forward"],
    ["K", "skip-forward"], ["b", "bookmark"], ["F", "toggle-follow"],
    ["M", undefined], [" ", undefined],
  ] satisfies [string, ReturnType<typeof annotatorShortcut>][];
  for (const [pressed, result] of shortcuts) {
    assert.equal(annotatorShortcut({ ...key, key: pressed }, false, true), result);
  }
});

test("ignores transcript-only shortcuts (b, f, j, k) when transcript view is hidden", () => {
  for (const pressed of ["b", "B", "f", "F", "j", "J", "k", "K"]) {
    assert.equal(annotatorShortcut({ ...key, key: pressed }, false, false), undefined);
  }
  assert.equal(annotatorShortcut({ ...key, key: "ArrowLeft" }, false, false), "skip-back");
  assert.equal(annotatorShortcut({ ...key, key: "ArrowRight" }, false, false), "skip-forward");
});

test("leaves editors, modifiers, and composing events alone; only skips may repeat", () => {
  assert.equal(annotatorShortcut({ ...key, key: "b" }, true), undefined);
  for (const modifier of ["metaKey", "ctrlKey", "altKey", "shiftKey", "defaultPrevented", "isComposing", "repeat"]) {
    assert.equal(annotatorShortcut({ ...key, key: "f", [modifier]: true }, false), undefined);
  }
  assert.equal(annotatorShortcut({ ...key, key: "j", repeat: true }, false), "skip-back");
});

test("blocks shortcuts inside interactive controls, sidebar, ask dock, and open details", (t) => {
  const previousElement = globalThis.Element;
  const previousHtmlElement = globalThis.HTMLElement;
  class FakeElement extends EventTarget {
    private matched: ReadonlySet<string>;
    constructor(matched: readonly string[] = []) {
      super();
      this.matched = new Set(matched);
    }
    closest(selector: string) {
      return selector.split(",").map((part) => part.trim()).some((part) => this.matched.has(part)) ? this : null;
    }
  }
  class FakeHtmlElement extends FakeElement {
    isContentEditable: boolean;
    constructor(matched: readonly string[] = [], editable = false) {
      super(matched);
      this.isContentEditable = editable;
    }
  }
  Object.defineProperty(globalThis, "Element", { value: FakeElement, configurable: true });
  Object.defineProperty(globalThis, "HTMLElement", { value: FakeHtmlElement, configurable: true });
  t.after(() => {
    Object.defineProperty(globalThis, "Element", { value: previousElement, configurable: true });
    Object.defineProperty(globalThis, "HTMLElement", { value: previousHtmlElement, configurable: true });
  });

  assert.equal(shortcutTargetBlocked(null), false);
  assert.equal(shortcutTargetBlocked(new FakeHtmlElement([])), false);
  assert.equal(shortcutTargetBlocked(new FakeHtmlElement([], true)), true);
  for (const match of ["input", "textarea", "select", "button", "summary", "a", "[role=slider]", "#library", ".ask-dock", "details[open]"]) {
    assert.equal(shortcutTargetBlocked(new FakeHtmlElement([match])), true, `expected ${match} to block shortcuts`);
  }
});

test("formats platform-aware shortcut labels", () => {
  assert.equal(isApplePlatform({ platform: "MacIntel", userAgent: "" }), true);
  assert.equal(isApplePlatform({ platform: "Win32", userAgent: "Windows NT 10.0" }), false);
  assert.equal(shortcutLabel("F", { platform: "MacIntel" }), "⌘F");
  assert.equal(shortcutLabel("F", { platform: "Linux x86_64" }), "Ctrl+F");
  assert.equal(shortcutLabel("K", { userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0)" }), "⌘K");
});

test("playback store notifies subscribers only when time changes and supports unsubscribe", () => {
  const store = createPlaybackStore();
  let calls = 0;
  const unsub = store.subscribe(() => { calls += 1; });
  assert.equal(store.getTime(), 0);
  store.setTime(0);
  assert.equal(calls, 0);
  store.setTime(12.5);
  assert.equal(store.getTime(), 12.5);
  assert.equal(calls, 1);
  store.setTime(12.5);
  assert.equal(calls, 1);
  unsub();
  store.setTime(20);
  assert.equal(store.getTime(), 20);
  assert.equal(calls, 1);
});
