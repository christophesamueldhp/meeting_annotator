# App UI redesign ("Ribbon") implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Restyle the desktop app to the approved "Ribbon" design: one bundled typeface, light and dark tokens, speaker colours that link lanes, transcript, notes and sidebar, and a recording page with live activity lanes.

**Architecture:** Layout logic goes into pure TypeScript modules under `app/src/lib/` with Node built-in tests. One new Rust command (`meeting_strips`) gives the sidebar a 48-slice speaker strip per finished meeting. React components are restyled around one stylesheet of CSS custom properties. Behaviour (recording, transcription, notes, export) does not change.

**Tech stack:** React 19 and TypeScript (Vite, Tauri 2 webview), Rust (Tauri commands), `node --test` (Node 26 strips TypeScript types), Plus Jakarta Sans (OFL, vendored woff2).

**Spec:** `docs/superpowers/specs/2026-10-03-ui-redesign-design.md`. Read §4 (tokens, type, buttons) and §5 (screens) before Task 3.

**Conventions for every task**
- Work on branch `feat/ui-redesign`. Subagents stage with explicit paths; the controller commits.
- Cargo needs `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` first.
- Frontend checks run from `app/`: `npm test`, `npm run typecheck`.
- Rust checks run from the repo root: `cargo test -p annotator-app` and `cargo clippy --workspace --all-targets -- -D warnings`.
- Between Task 3 and Task 7 the app builds and works, but some panes keep old class names until their task, so they look unstyled. That is expected.

---

### Task 1: Pure layout helpers and the Node test runner

**Files:**
- Create: `app/src/lib/timeline.ts`, `app/src/lib/timeline.test.ts`
- Create: `app/src/lib/groups.ts`, `app/src/lib/groups.test.ts`
- Create: `app/src/lib/activity.ts`, `app/src/lib/activity.test.ts`
- Create: `app/src/format.test.ts`
- Modify: `app/src/format.ts` (add `formatDateTime`)
- Modify: `app/src/strings.ts` (add three group labels)
- Modify: `app/package.json` (script `test`), `app/tsconfig.json` (exclude tests)

- [ ] **Step 1: Wire up the test runner**

In `app/package.json`, add to `"scripts"`:

```json
    "test": "node --test src/",
```

There are no `@types/node`. Node strips the types from the tests, and `tsc` skips them. In `app/tsconfig.json`, after `"include": ["src"]` add:

```json
  "include": ["src"],
  "exclude": ["src/**/*.test.ts"]
```

- [ ] **Step 2: Write the failing tests**

`app/src/lib/timeline.test.ts`:

```ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { currentIndex, lanes, meetingLength, ownerIndex, speakerColor, stripRuns, ticks } from "./timeline.ts";

const segs = [
  { speaker: "a", start: 0, end: 10 },
  { speaker: "b", start: 10, end: 40 },
  { speaker: "a", start: 50, end: 60 },
];

test("lanes give each speaker its share of speech and its spans in percent", () => {
  assert.deepEqual(lanes(segs, ["a", "b"], 100), [
    { label: "a", index: 0, share: 40, spans: [{ left: 0, width: 10 }, { left: 50, width: 10 }] },
    { label: "b", index: 1, share: 60, spans: [{ left: 10, width: 30 }] },
  ]);
});

test("lanes are empty for an empty meeting", () => {
  assert.deepEqual(lanes([], ["a"], 0), [{ label: "a", index: 0, share: 0, spans: [] }]);
});

test("meeting length falls back to the last segment end", () => {
  assert.equal(meetingLength(segs, 0), 60);
  assert.equal(meetingLength(segs, 75), 75);
});

test("ticks use the smallest step that gives at most six", () => {
  assert.deepEqual(ticks(2530), [0, 600, 1200, 1800, 2400]);
  assert.deepEqual(ticks(240), [0, 60, 120, 180, 240]);
  assert.deepEqual(ticks(4 * 3600), [0, 3600, 7200, 10800, 14400]);
  assert.deepEqual(ticks(0), []);
});

test("the current segment is the last one that started", () => {
  const starts = [{ start: 2 }, { start: 5 }, { start: 9 }];
  assert.equal(currentIndex(starts, 6), 1);
  assert.equal(currentIndex(starts, 9), 2);
  assert.equal(currentIndex(starts, 1), -1);
});

test("strip runs merge equal neighbours", () => {
  assert.deepEqual(stripRuns([0, 0, null, 1]), [
    { index: 0, width: 50 },
    { index: null, width: 25 },
    { index: 1, width: 25 },
  ]);
  assert.deepEqual(stripRuns([]), []);
});

test("owners match speaker names without case or spaces", () => {
  assert.equal(ownerIndex("  rina ", ["Saya", "Rina"]), 1);
  assert.equal(ownerIndex("Tono", ["Saya", "Rina"]), null);
  assert.equal(ownerIndex(null, ["Saya"]), null);
});

test("speaker colours cycle through eight", () => {
  assert.equal(speakerColor(1), "var(--spk-1)");
  assert.equal(speakerColor(9), "var(--spk-1)");
});
```

`app/src/lib/groups.test.ts`:

```ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { groupMeetings, timeLabel } from "./groups.ts";

const at = (y: number, m: number, d: number, h = 12, min = 0) => new Date(y, m, d, h, min).getTime() / 1000;
const now = new Date(2026, 9, 3, 18, 0);

test("meetings group into today, yesterday, previous 7 days, then months", () => {
  const metas = [at(2026, 9, 3, 14, 5), at(2026, 9, 3, 9, 30), at(2026, 9, 2), at(2026, 8, 28), at(2026, 8, 26), at(2026, 7, 30)].map(
    (created_at, i) => ({ id: String(i), created_at }),
  );
  assert.deepEqual(
    groupMeetings(metas, now).map((g) => [g.label, g.items.map((m) => m.id)]),
    [
      ["Today", ["0", "1"]],
      ["Yesterday", ["2"]],
      ["Previous 7 days", ["3"]],
      ["September 2026", ["4"]],
      ["August 2026", ["5"]],
    ],
  );
});

test("time label is the time for today and yesterday, else the date", () => {
  assert.equal(timeLabel(at(2026, 9, 3, 14, 5), now), "14:05");
  assert.equal(timeLabel(at(2026, 9, 2, 9, 30), now), "09:30");
  assert.equal(timeLabel(at(2026, 7, 28), now), "28 Aug");
});
```

`app/src/lib/activity.test.ts`:

```ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { activitySpans, addSample, litBars } from "./activity.ts";

test("samples keep the loudest value per whole second, without mutating", () => {
  const first = addSample([], 2.4, 0.05);
  assert.deepEqual(first, [0, 0, 0.05]);
  assert.deepEqual(addSample(first, 2.9, 0.01), [0, 0, 0.05]);
  assert.deepEqual(first, [0, 0, 0.05]);
  assert.deepEqual(addSample([], -1, 0.5), []);
});

test("active seconds merge into spans over the elapsed time", () => {
  assert.deepEqual(activitySpans([0.05, 0.05, 0, 0.03], 4), [
    { left: 0, width: 50 },
    { left: 75, width: 25 },
  ]);
});

test("the running second is clipped to the elapsed time", () => {
  assert.deepEqual(activitySpans([0.05, 0.05], 1.5), [{ left: 0, width: 100 }]);
  assert.deepEqual(activitySpans([0, 0, 0.05], 2), []);
  assert.deepEqual(activitySpans([0.05], 0), []);
});

test("signal bars follow the old meter scale", () => {
  assert.equal(litBars(0), 0);
  assert.equal(litBars(0.1), 2);
  assert.equal(litBars(0.5), 5);
});
```

`app/src/format.test.ts`:

```ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { formatDateTime } from "./format.ts";

test("date and time read like 3 Oct, 14:05", () => {
  assert.equal(formatDateTime(new Date(2026, 9, 3, 14, 5).getTime() / 1000), "3 Oct, 14:05");
});
```

- [ ] **Step 3: Run the tests to see them fail**

Run: `cd app && npm test`
Expected: FAIL, `Cannot find module` for `./timeline.ts`, `./groups.ts`, `./activity.ts`, and `formatDateTime` is not exported.

- [ ] **Step 4: Implement**

`app/src/lib/timeline.ts`:

```ts
/** Layout of speakers over the meeting's time line: lanes, ticks, strips. All percentages are of the meeting length. */

export interface TimedSegment {
  speaker: string;
  start: number;
  end: number;
}

export interface Span {
  left: number;
  width: number;
}

export interface Lane {
  label: string;
  /** Position in the speakers list, which picks the colour. */
  index: number;
  /** Share of all speech time, rounded to whole percent. */
  share: number;
  spans: Span[];
}

/** One entry per slice of the meeting: the index of the speaker who talks most, or null. */
export type Strip = (number | null)[];

export interface Run {
  index: number | null;
  width: number;
}

const PALETTE_SIZE = 8;
const TICK_STEPS_S = [60, 300, 600, 1800, 3600];
const MAX_TICK_GAPS = 5;

export const speakerColor = (index: number) => `var(--spk-${index % PALETTE_SIZE})`;

export function meetingLength(segments: TimedSegment[], duration: number): number {
  return duration > 0 ? duration : segments.reduce((max, s) => Math.max(max, s.end), 0);
}

const spoken = (segments: TimedSegment[]) => segments.reduce((sum, s) => sum + Math.max(0, s.end - s.start), 0);

export function lanes(segments: TimedSegment[], labels: string[], duration: number): Lane[] {
  const total = meetingLength(segments, duration);
  const all = spoken(segments);
  return labels.map((label, index) => {
    const own = segments.filter((s) => s.speaker === label);
    return {
      label,
      index,
      share: all > 0 ? Math.round((100 * spoken(own)) / all) : 0,
      spans: total > 0 ? own.map((s) => ({ left: (100 * s.start) / total, width: (100 * (s.end - s.start)) / total })) : [],
    };
  });
}

export function ticks(duration: number): number[] {
  if (duration <= 0) return [];
  const step = TICK_STEPS_S.find((s) => Math.floor(duration / s) <= MAX_TICK_GAPS) ?? TICK_STEPS_S[TICK_STEPS_S.length - 1];
  return Array.from({ length: Math.floor(duration / step) + 1 }, (_, i) => i * step);
}

/** Index of the last segment that started at or before `t`, or -1. Segments are in time order. */
export function currentIndex(segments: { start: number }[], t: number): number {
  let found = -1;
  segments.forEach((s, i) => {
    if (s.start <= t) found = i;
  });
  return found;
}

export function stripRuns(strip: Strip): Run[] {
  const runs: Run[] = [];
  for (const index of strip) {
    const last = runs[runs.length - 1];
    if (last && last.index === index) last.width += 100 / strip.length;
    else runs.push({ index, width: 100 / strip.length });
  }
  return runs;
}

/** Index of the speaker whose name is the action item's owner, or null. */
export function ownerIndex(owner: string | null, names: string[]): number | null {
  const wanted = owner?.trim().toLowerCase();
  if (!wanted) return null;
  const i = names.findIndex((n) => n.trim().toLowerCase() === wanted);
  return i < 0 ? null : i;
}
```

`app/src/lib/groups.ts`:

```ts
import { formatDate } from "../format.ts";
import { S } from "../strings.ts";

export interface Group<T> {
  label: string;
  items: T[];
}

const DAY_MS = 86_400_000;
const WEEK_DAYS = 7;

const dayStart = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
const pad = (n: number) => String(n).padStart(2, "0");

/** Whole local days between the meeting and `now` (rounded, so daylight-saving shifts don't matter). */
function daysAgo(createdAt: number, now: Date): number {
  return Math.round((dayStart(now) - dayStart(new Date(createdAt * 1000))) / DAY_MS);
}

function groupLabel(createdAt: number, now: Date): string {
  const days = daysAgo(createdAt, now);
  if (days <= 0) return S.today;
  if (days === 1) return S.yesterday;
  if (days < WEEK_DAYS) return S.previousWeek;
  return new Date(createdAt * 1000).toLocaleDateString("en-GB", { month: "long", year: "numeric" });
}

/** Meetings (newest first) under day and month headings. */
export function groupMeetings<T extends { created_at: number }>(metas: T[], now: Date): Group<T>[] {
  const groups: Group<T>[] = [];
  for (const meta of metas) {
    const label = groupLabel(meta.created_at, now);
    const last = groups[groups.length - 1];
    if (last && last.label === label) last.items.push(meta);
    else groups.push({ label, items: [meta] });
  }
  return groups;
}

/** Time of day for today and yesterday, else the date. */
export function timeLabel(createdAt: number, now: Date): string {
  if (daysAgo(createdAt, now) > 1) return formatDate(createdAt);
  const d = new Date(createdAt * 1000);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
```

`app/src/lib/activity.ts`:

```ts
import type { Span } from "./timeline.ts";

/** A second counts as speech when its loudest level reaches this RMS. */
export const ACTIVE_RMS = 0.02;
const BARS = 5;
/** Speech RMS is usually below 0.25, so levels are scaled up (as the old meter did). */
const LEVEL_GAIN = 4;

/** Loudest RMS per whole second since the recording started; returns a new array. */
export function addSample(buckets: number[], elapsedS: number, rms: number): number[] {
  const i = Math.floor(elapsedS);
  if (i < 0) return buckets;
  const next = buckets.length > i ? buckets.slice() : [...buckets, ...new Array<number>(i + 1 - buckets.length).fill(0)];
  next[i] = Math.max(next[i], rms);
  return next;
}

/** Runs of active seconds as spans over the elapsed time, in percent. */
export function activitySpans(buckets: number[], elapsedS: number): Span[] {
  if (elapsedS <= 0) return [];
  const spans: Span[] = [];
  let start = -1;
  for (let i = 0; i <= buckets.length; i++) {
    const active = i < buckets.length && buckets[i] >= ACTIVE_RMS;
    if (active && start < 0) start = i;
    if (!active && start >= 0) {
      const end = Math.min(i, elapsedS);
      if (end > start) spans.push({ left: (100 * start) / elapsedS, width: (100 * (end - start)) / elapsedS });
      start = -1;
    }
  }
  return spans;
}

export function litBars(rms: number): number {
  return Math.ceil(Math.min(1, rms * LEVEL_GAIN) * BARS);
}
```

In `app/src/format.ts`, add after `formatDate`:

```ts
export function formatDateTime(unixSeconds: number): string {
  const d = new Date(unixSeconds * 1000);
  return `${formatDate(unixSeconds)}, ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
```

In `app/src/strings.ts`, add after `noMeetings: "No meetings yet.",`:

```ts
  today: "Today",
  yesterday: "Yesterday",
  previousWeek: "Previous 7 days",
```

- [ ] **Step 5: Run the tests and the type check**

Run: `cd app && npm test && npm run typecheck`
Expected: `ℹ pass 15`, `ℹ fail 0`; `tsc` prints nothing.

- [ ] **Step 6: Commit**

```bash
git add app/package.json app/tsconfig.json app/src/lib app/src/format.ts app/src/format.test.ts app/src/strings.ts
git commit -m "feat(app): layout helpers for speaker lanes, day groups and live activity"
```

---

### Task 2: Speaker strips from the backend

**Files:**
- Modify: `app/src-tauri/src/library.rs` (add `speaker_strip` after `speakers`, tests in `mod tests`)
- Modify: `app/src-tauri/src/commands.rs` (add `STRIP_BUCKETS`, `strips`, `meeting_strips`, a test)
- Modify: `app/src-tauri/src/lib.rs` (register the command)
- Modify: `app/src/api.ts` (add `meetingStrips`)

- [ ] **Step 1: Write the failing library tests**

In `library.rs`, inside `pub(crate) mod tests`, add:

```rust
    #[test]
    fn strip_marks_who_talks_most_per_slice() {
        // Segments of one second at 0, 1 and 2; the meeting is 9 s long.
        let t = transcript(&["spk1", "spk0", "spk1"]);
        assert_eq!(speaker_strip(&t, 3), vec![Some(0), None, None]);
        assert_eq!(
            speaker_strip(&t, 9),
            vec![Some(0), Some(1), Some(0), None, None, None, None, None, None]
        );
    }

    #[test]
    fn strip_indexes_follow_the_speakers_order() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let t = transcript(&["spk1", "spk0", "spk2"]);
        let labels: Vec<String> = speakers(&m, &t).into_iter().map(|s| s.label).collect();
        let strip = speaker_strip(&t, 9);
        for (i, seg) in t.segments.iter().enumerate() {
            assert_eq!(labels[strip[i].unwrap() as usize], seg.speaker);
        }
    }

    #[test]
    fn strip_ties_go_to_the_earlier_speaker() {
        let t = transcript(&["spk0", "spk1"]);
        assert_eq!(speaker_strip(&t, 1), vec![Some(0)]);
    }

    #[test]
    fn strip_of_an_empty_transcript_is_silent() {
        let mut t = transcript(&["spk0"]);
        t.segments.clear();
        assert_eq!(speaker_strip(&t, 2), vec![None, None]);
    }

    #[test]
    fn strip_falls_back_to_the_last_segment_end() {
        let mut t = transcript(&["spk0", "spk1"]);
        t.audio.duration_s = 0.0;
        assert_eq!(speaker_strip(&t, 2), vec![Some(0), Some(1)]);
    }
```

- [ ] **Step 2: Run them to see them fail**

Run: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH" && cargo test -p annotator-app strip_`
Expected: compile error, `cannot find function speaker_strip`.

- [ ] **Step 3: Implement `speaker_strip`**

In `library.rs`, after `pub fn speakers(...)`:

```rust
/// Who talks most in each of `buckets` equal slices of the meeting, as an index into
/// `speakers(meta, t)` (first appearance order); `None` where nobody talks.
pub fn speaker_strip(t: &Transcript, buckets: usize) -> Vec<Option<u8>> {
    let mut order: Vec<&str> = Vec::new();
    for seg in &t.segments {
        if !order.contains(&seg.speaker.as_str()) {
            order.push(&seg.speaker);
        }
    }
    let last_end = t.segments.iter().map(|s| s.end).fold(0.0, f64::max);
    let duration = if t.audio.duration_s > 0.0 {
        t.audio.duration_s
    } else {
        last_end
    };
    if duration <= 0.0 {
        return vec![None; buckets];
    }
    let width = duration / buckets as f64;
    (0..buckets)
        .map(|b| {
            let (lo, hi) = (b as f64 * width, (b + 1) as f64 * width);
            let mut talk = vec![0.0_f64; order.len()];
            for seg in &t.segments {
                let overlap = seg.end.min(hi) - seg.start.max(lo);
                if overlap > 0.0 {
                    let i = order.iter().position(|s| *s == seg.speaker).expect("listed above");
                    talk[i] += overlap;
                }
            }
            talk.iter()
                .enumerate()
                .filter(|(_, t)| **t > 0.0)
                // On equal talk time the earlier speaker wins.
                .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(&a.0)))
                .map(|(i, _)| u8::try_from(i).unwrap_or(u8::MAX))
        })
        .collect()
}
```

- [ ] **Step 4: Run the library tests**

Run: `cargo test -p annotator-app strip_`
Expected: 5 passed.

- [ ] **Step 5: Write the failing command test**

In `commands.rs`, inside `mod tests`, add:

```rust
    #[test]
    fn strips_cover_ready_meetings_and_skip_unreadable_transcripts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("meetings");
        let lib = Library::new(&root);
        let one_speaker = crate::library::tests::transcript(&["spk0"]);
        let ready = lib
            .create("A", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&ready.id, &one_speaker).unwrap();
        let broken = lib
            .create("B", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        fs::write(root.join(&broken.id).join("transcript.json"), "{").unwrap();
        let failed = lib
            .create("C", Source::Recorded, "wav", None, Status::Failed)
            .unwrap();
        lib.save_transcript(&failed.id, &one_speaker).unwrap();

        let got = strips(&lib).unwrap();
        assert_eq!(got.keys().collect::<Vec<_>>(), vec![&ready.id]);
        assert_eq!(got[&ready.id].len(), STRIP_BUCKETS);
    }
```

Run: `cargo test -p annotator-app strips_cover`
Expected: compile error, `cannot find function strips`.

- [ ] **Step 6: Implement the command**

In `commands.rs`, change `use std::collections::HashSet;` to:

```rust
use std::collections::{HashMap, HashSet};
```

After `readable_notes`:

```rust
/// Slices per meeting in the sidebar strip.
pub const STRIP_BUCKETS: usize = 48;

/// Sidebar strips of every finished meeting; an unreadable transcript is skipped.
fn strips(lib: &Library) -> anyhow::Result<HashMap<String, Vec<Option<u8>>>> {
    let mut out = HashMap::new();
    for meta in lib.list()? {
        if meta.status != Status::Ready {
            continue;
        }
        match lib.load_transcript(&meta.id) {
            Ok(Some(t)) => {
                out.insert(meta.id, library::speaker_strip(&t, STRIP_BUCKETS));
            }
            Ok(None) => {}
            Err(e) => eprintln!("ignoring unreadable transcript of meeting {}: {e:#}", meta.id),
        }
    }
    Ok(out)
}
```

After `get_meeting`:

```rust
/// `async` so reading every transcript happens off the main thread.
#[tauri::command(async)]
pub fn meeting_strips(state: State<'_, AppState>) -> Res<HashMap<String, Vec<Option<u8>>>> {
    strips(&state.library).map_err(err)
}
```

In `lib.rs`, add `commands::meeting_strips,` after `commands::get_meeting,` in `generate_handler!`.

In `app/src/api.ts`, add after `getMeeting`:

```ts
  meetingStrips: () => invoke<Record<string, (number | null)[]>>("meeting_strips"),
```

- [ ] **Step 7: Run all Rust checks**

Run: `cargo test -p annotator-app && cargo clippy --workspace --all-targets -- -D warnings`
Expected: all tests pass (6 more than before), clippy prints no warnings.

Run: `cd app && npm run typecheck`
Expected: no output.

- [ ] **Step 8: Commit**

```bash
git add app/src-tauri/src/library.rs app/src-tauri/src/commands.rs app/src-tauri/src/lib.rs app/src/api.ts
git commit -m "feat(app): speaker strips of finished meetings for the sidebar"
```

---

### Task 3: Visual foundation (font, tokens, stylesheet, icons, simple panes)

**Files:**
- Create: `app/src/assets/fonts/plus-jakarta-sans-latin-wght-normal.woff2`, `app/src/assets/fonts/OFL.txt`
- Create: `app/src/components/Icon.tsx`, `app/src/components/InlineInput.tsx`
- Replace: `app/src/styles.css`
- Modify: `app/src/strings.ts`
- Replace: `app/src/components/PaneHeader.tsx`, `Confirm.tsx`, `Toast.tsx`, `SpeakersSelect.tsx`, `ProgressPane.tsx`, `StatusPane.tsx`, `SetupScreen.tsx`
- Modify: `app/src/components/TranscriptPane.tsx` (import `InlineInput` from its new file), `app/src/App.tsx` (empty pane)

No test covers CSS or JSX here. The checks are `npm run typecheck`, `npm run build`, and the visual pass in Step 9.

- [ ] **Step 1: Vendor the font**

```bash
mkdir -p app/src/assets/fonts
B=https://cdn.jsdelivr.net/npm/@fontsource-variable/plus-jakarta-sans@5.3.0
curl -fsSL -o app/src/assets/fonts/plus-jakarta-sans-latin-wght-normal.woff2 "$B/files/plus-jakarta-sans-latin-wght-normal.woff2"
curl -fsSL -o app/src/assets/fonts/OFL.txt "$B/LICENSE"
ls -l app/src/assets/fonts
```

Expected: the woff2 is 27348 bytes; `OFL.txt` starts with "Copyright 2020 The Plus Jakarta Sans Project Authors".

- [ ] **Step 2: Add `Icon.tsx`**

```tsx
import type { ReactNode } from "react";

const FILLED = { fill: "currentColor", stroke: "none" };

const SHAPES = {
  record: <circle cx="8" cy="8" r="4.5" {...FILLED} />,
  stop: <rect x="3" y="3" width="10" height="10" rx="2" {...FILLED} />,
  play: <path d="M5 3v10l8-5z" {...FILLED} />,
  pause: (
    <>
      <rect x="4" y="3" width="2.8" height="10" rx="1" {...FILLED} />
      <rect x="9.2" y="3" width="2.8" height="10" rx="1" {...FILLED} />
    </>
  ),
  import: <path d="M8 2v8m0 0L5 7m3 3 3-3M3 11v2h10v-2" />,
  export: <path d="M8 10V2m0 0L5 5m3-3 3 3M3 9v4h10V9" />,
  more: (
    <>
      <circle cx="3.5" cy="8" r="1.3" {...FILLED} />
      <circle cx="8" cy="8" r="1.3" {...FILLED} />
      <circle cx="12.5" cy="8" r="1.3" {...FILLED} />
    </>
  ),
  regenerate: <path d="M13 8a5 5 0 1 1-1.6-3.7M13 2.5v3h-3" />,
} satisfies Record<string, ReactNode>;

export type IconName = keyof typeof SHAPES;

/** Decorative stroke icon; the button around it carries the text or `aria-label`. */
export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {SHAPES[name]}
    </svg>
  );
}
```

- [ ] **Step 3: Move `InlineInput` into its own file**

Create `app/src/components/InlineInput.tsx` with the function now at the bottom of `TranscriptPane.tsx`, exported:

```tsx
import { useRef, useState } from "react";

/** Enter or blur saves, Escape restores; `onDone` fires once. */
export function InlineInput({ initial, className, onDone }: { initial: string; className: string; onDone: (value: string) => void }) {
  const [value, setValue] = useState(initial);
  const finished = useRef(false);
  const finish = (v: string) => {
    if (finished.current) return;
    finished.current = true;
    onDone(v);
  };
  return (
    <input
      className={className}
      autoFocus
      value={value}
      onChange={(e) => setValue(e.target.value)}
      onBlur={() => finish(value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") finish(value);
        if (e.key === "Escape") finish(initial);
      }}
    />
  );
}
```

In `TranscriptPane.tsx`, delete the local `InlineInput` function and add `import { InlineInput } from "./InlineInput";`.

- [ ] **Step 4: Replace `styles.css`**

```css
@font-face {
  font-family: "Plus Jakarta Sans";
  font-style: normal;
  font-weight: 200 800;
  font-display: swap;
  src: url("./assets/fonts/plus-jakarta-sans-latin-wght-normal.woff2") format("woff2");
}

:root {
  --bg: #ffffff;
  --panel: #f4f5f7;
  --well: #e7e9ed;
  --raised: #ffffff;
  --dialog: #ffffff;
  --line: #e1e4e9;
  --divider: #e7e9ed;
  --ink: #15171c;
  --text: #15171c;
  --muted: #5c6370;
  --inverse: #15171c;
  --on-inverse: #ffffff;
  --playhead: #15171c;
  --record: #d1343c;
  --record-mark: #d1343c;
  --record-text: #b42a31;
  --focus: #3657d6;
  --on-speaker: #ffffff;
  --float: 0 8px 24px rgb(0 0 0 / 0.12);
  --spk-0: #3657d6;
  --spk-1: #d9731a;
  --spk-2: #12857a;
  --spk-3: #8b3fa8;
  --spk-4: #c93d7e;
  --spk-5: #7a8a1e;
  --spk-6: #2b8fd1;
  --spk-7: #8a5a3c;
  color-scheme: light;
  font: 15px/1.5 "Plus Jakarta Sans", system-ui, sans-serif;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #121418;
    --panel: #1a1d22;
    --well: #121418;
    --raised: #22262c;
    --dialog: #22262c;
    --line: #2e333a;
    --divider: #2a2f36;
    --ink: #e8eaed;
    --text: #d3d6db;
    --muted: #9aa1ac;
    --inverse: #e8eaed;
    --on-inverse: #121418;
    --playhead: #ffffff;
    --record-mark: #f0565c;
    --record-text: #f47a7f;
    --focus: #8fa6ff;
    --on-speaker: #121418;
    --float: 0 8px 24px rgb(0 0 0 / 0.4);
    --spk-0: #7d95ff;
    --spk-1: #f2994a;
    --spk-2: #34bfae;
    --spk-3: #c084e0;
    --spk-4: #f07aae;
    --spk-5: #b5c547;
    --spk-6: #5cb8f0;
    --spk-7: #c9946c;
    color-scheme: dark;
  }
}

/* Base */
* { box-sizing: border-box; }
html, body, #root { height: 100%; margin: 0; }
body { background: var(--bg); color: var(--ink); -webkit-font-smoothing: antialiased; }
h1, h2, h3, p { margin: 0; }
button, select, input { font: inherit; color: inherit; }
button { cursor: pointer; }
button:disabled { cursor: default; opacity: 0.6; }
:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
select { height: 32px; border: 1px solid var(--line); border-radius: 8px; padding: 0 8px; background: var(--raised); }
.muted { color: var(--muted); }
.error-text { color: var(--record-text); white-space: pre-wrap; }
.num { font-variant-numeric: tabular-nums; }
.lead { font-size: 16px; color: var(--muted); }
.section-title { font-size: 18px; font-weight: 800; letter-spacing: -0.015em; }

/* Buttons */
.btn { display: inline-flex; align-items: center; justify-content: center; gap: 8px; height: 38px; padding: 0 14px; border-radius: 12px; border: 1px solid transparent; font-size: 14px; font-weight: 600; white-space: nowrap; }
.btn-primary { background: var(--inverse); color: var(--on-inverse); }
.btn-secondary { background: var(--raised); border-color: var(--line); }
.btn-danger { background: var(--record); color: #ffffff; }
.btn-large { height: 48px; padding: 0 22px; font-size: 15px; font-weight: 700; }
.icon-btn { width: 38px; height: 38px; display: inline-grid; place-items: center; padding: 0; border-radius: 10px; border: 1px solid var(--line); background: var(--raised); }
.icon-btn.small { width: 30px; height: 30px; border-radius: 8px; }
.stop-mark { display: inline-flex; color: var(--record-mark); }

/* Shell */
.app { display: flex; height: 100%; }
.pane { flex: 1; min-width: 0; overflow-y: auto; container-type: inline-size; }
.pane-body { padding: 32px 40px 64px; display: flex; flex-direction: column; gap: 28px; }
.empty { padding: 32px 40px; }

/* Sidebar */
.sidebar { flex: 0 0 264px; overflow-y: auto; background: var(--panel); padding: 20px 14px; display: flex; flex-direction: column; gap: 16px; }
.sidebar-actions { display: flex; flex-direction: column; gap: 8px; }
.record-btn { height: 46px; border: 0; border-radius: 12px; background: var(--record); color: #ffffff; font-weight: 700; display: flex; align-items: center; justify-content: center; gap: 8px; }
.record-btn:disabled { background: var(--well); color: var(--muted); opacity: 1; }
.record-btn:disabled svg { color: var(--record-mark); }
.segmented { display: flex; padding: 3px; border-radius: 10px; background: var(--well); font-size: 13px; }
.segmented button { flex: 1; border: 0; border-radius: 8px; background: transparent; padding: 5px 0; color: var(--muted); }
.segmented button[aria-pressed="true"] { background: var(--raised); color: var(--ink); font-weight: 700; }
.import-btn { height: 34px; border: 0; border-radius: 10px; background: transparent; color: var(--muted); display: flex; align-items: center; justify-content: center; gap: 8px; font-size: 13px; }
.import-btn:hover { color: var(--ink); }
.groups { display: flex; flex-direction: column; gap: 14px; }
.group { display: flex; flex-direction: column; gap: 2px; }
.group h2 { margin-bottom: 4px; padding: 0 10px; font-size: 12px; font-weight: 600; color: var(--muted); }
.no-meetings { padding: 0 10px; font-size: 13px; color: var(--muted); }
.meeting { width: 100%; border: 0; border-radius: 10px; background: transparent; text-align: left; padding: 9px 10px; display: flex; flex-direction: column; gap: 6px; font-size: 14px; font-weight: 500; }
.meeting:hover { background: var(--well); }
.meeting[aria-current="true"] { background: var(--raised); box-shadow: 0 0 0 1px var(--line); font-weight: 700; }
.meeting-title { width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.meeting-sub { width: 100%; display: flex; align-items: center; gap: 8px; font-size: 12px; font-weight: 400; color: var(--muted); font-variant-numeric: tabular-nums; }
.meeting-time { flex: none; min-width: 36px; }
.meeting-status { flex: none; min-width: 40px; text-align: right; }
.meeting-status.alert { color: var(--record-text); }
.meeting-status.live { color: var(--record-text); font-weight: 700; }
.strip { flex: 1; display: flex; gap: 1px; height: 4px; border-radius: 2px; overflow: hidden; background: var(--well); }
.strip > span { flex: none; height: 100%; }

/* Meeting header and menus */
.pane-header { display: flex; justify-content: space-between; align-items: flex-start; gap: 16px; }
.pane-title { display: flex; flex-direction: column; gap: 6px; min-width: 0; }
.pane-title h1 { font-size: 32px; font-weight: 800; line-height: 1.1; letter-spacing: -0.03em; }
.meta-row { display: flex; flex-wrap: wrap; gap: 4px 16px; font-size: 13px; color: var(--muted); }
.title-input { width: 100%; max-width: 560px; border: 1px solid var(--line); border-radius: 10px; padding: 0 8px; background: var(--raised); font-size: 32px; font-weight: 800; letter-spacing: -0.03em; }
.header-actions { display: flex; gap: 8px; flex: none; }
.menu { position: relative; }
.menu > summary { list-style: none; cursor: pointer; }
.menu > summary::-webkit-details-marker { display: none; }
.menu-items { position: absolute; right: 0; top: calc(100% + 6px); z-index: 5; min-width: 180px; padding: 6px; display: flex; flex-direction: column; background: var(--raised); border: 1px solid var(--line); border-radius: 12px; box-shadow: var(--float); }
.menu-items button { height: 36px; border: 0; border-radius: 8px; background: none; text-align: left; padding: 0 10px; font-size: 14px; }
.menu-items button:hover { background: var(--panel); }
.menu-items .danger-item { color: var(--record-text); }

/* Player and speaker lanes */
.player { display: flex; flex-direction: column; gap: 10px; }
.player-bar { display: flex; align-items: center; gap: 12px; font-size: 13px; font-variant-numeric: tabular-nums; }
.play-btn { flex: none; width: 40px; height: 40px; border-radius: 999px; border: 0; padding: 0; background: var(--inverse); color: var(--on-inverse); display: grid; place-items: center; }
.lanes { display: grid; grid-template-columns: 132px minmax(0, 1fr); gap: 0 12px; }
.lane-names { display: flex; flex-direction: column; gap: 6px; min-width: 0; }
.lane-name { height: 16px; display: flex; align-items: center; gap: 6px; border: 0; background: none; padding: 0; font-size: 13px; text-align: left; white-space: nowrap; overflow: hidden; }
.lane-name strong { font-weight: 700; overflow: hidden; text-overflow: ellipsis; }
.lane-name .share { color: var(--muted); font-variant-numeric: tabular-nums; }
.lane-input { height: 22px; margin: -3px 0; width: 100%; border: 1px solid var(--line); border-radius: 6px; padding: 0 6px; background: var(--raised); font-size: 13px; }
.lane-tracks { position: relative; display: flex; flex-direction: column; gap: 6px; cursor: pointer; border-radius: 4px; }
.lane-track { position: relative; height: 16px; border-radius: 4px; background: var(--panel); }
.lane-track > span { position: absolute; top: 0; bottom: 0; min-width: 2px; border-radius: 3px; }
.playhead { position: absolute; top: -4px; bottom: -4px; width: 2px; margin-left: -1px; border-radius: 2px; background: var(--playhead); pointer-events: none; }
.ticks { position: relative; height: 16px; margin-left: 144px; font-size: 12px; color: var(--muted); font-variant-numeric: tabular-nums; }
.ticks span { position: absolute; top: 0; }

/* Notes and transcript columns */
.columns { display: grid; grid-template-columns: minmax(280px, 380px) minmax(0, 1fr); border-top: 1px solid var(--divider); }
.notes { min-width: 0; padding: 24px 32px 0 0; display: flex; flex-direction: column; gap: 18px; }
.transcript { min-width: 0; padding: 24px 0 0 32px; border-left: 1px solid var(--divider); display: flex; flex-direction: column; gap: 14px; }
@container (max-width: 800px) {
  .columns { grid-template-columns: minmax(0, 1fr); }
  .notes { padding-right: 0; }
  .transcript { margin-top: 24px; padding-left: 0; border-left: 0; border-top: 1px solid var(--divider); }
}
.section-head { display: flex; justify-content: space-between; align-items: center; gap: 10px; }
.section-tools { display: flex; gap: 6px; align-items: center; }
.notes-hint { font-size: 15px; color: var(--muted); }
.notes-lead { font-size: 16px; line-height: 1.6; color: var(--text); }
.notes-block { display: flex; flex-direction: column; gap: 6px; }
.notes-block h3 { font-size: 13px; font-weight: 700; color: var(--muted); }
.notes-block ul { margin: 0; padding-left: 18px; font-size: 15px; line-height: 1.6; color: var(--text); }
.notes-block ul.action-items { list-style: none; padding: 0; display: flex; flex-direction: column; gap: 12px; }
.notes-topic { display: flex; flex-direction: column; gap: 2px; }
.topic-title { font-size: 15px; font-weight: 700; color: var(--ink); }
.action-item { display: grid; grid-template-columns: 24px minmax(0, 1fr); gap: 10px; align-items: start; }
.avatar { width: 24px; height: 24px; border-radius: 999px; display: grid; place-items: center; font-size: 11px; font-weight: 800; color: var(--on-speaker); }
.avatar.unknown { background: var(--well); color: var(--muted); }
.action-body { display: flex; flex-direction: column; line-height: 1.45; }
.action-meta { font-size: 13px; color: var(--muted); }
.editable { border-radius: 4px; }
.editable:focus { outline: 2px solid var(--focus); outline-offset: 1px; }
.editable:empty::before { content: attr(data-placeholder); color: var(--muted); }
.segments { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
.segment { display: grid; grid-template-columns: 48px minmax(0, 1fr); gap: 10px; padding: 10px 12px; margin: 0 -12px; border-radius: 12px; }
.segment.current { background: var(--panel); }
.timestamp { align-self: start; margin-top: 1px; border: 0; background: none; padding: 0; text-align: left; font-size: 13px; color: var(--muted); font-variant-numeric: tabular-nums; }
.segment.current .timestamp { color: var(--ink); font-weight: 700; }
.segment-body { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.speaker-line { display: flex; align-items: center; gap: 7px; font-size: 13px; }
.speaker-line strong { font-weight: 700; }
.dot { flex: none; width: 8px; height: 8px; border-radius: 999px; }
.speaker-select { appearance: none; height: auto; max-width: 220px; border: 0; background: none; padding: 0; font-size: 13px; font-weight: 700; cursor: pointer; }
.segment-text { min-height: 1.6em; border-radius: 4px; font-size: 15px; line-height: 1.6; color: var(--text); }
.segment-text:focus { outline: 2px solid var(--focus); outline-offset: 2px; }

/* Recording */
.recording { padding: 56px 48px; display: flex; justify-content: center; }
.recording-inner { width: 100%; max-width: 720px; display: flex; flex-direction: column; gap: 32px; }
.recording-head { display: flex; justify-content: space-between; align-items: flex-end; gap: 20px; flex-wrap: wrap; }
.recording-title { display: flex; align-items: center; gap: 8px; font-size: 13px; color: var(--muted); }
.rec-dot { flex: none; width: 10px; height: 10px; border-radius: 999px; background: var(--record-mark); }
.timer { font-size: 80px; font-weight: 800; line-height: 1; letter-spacing: -0.045em; font-variant-numeric: tabular-nums; }
.recording-controls { display: flex; align-items: flex-end; gap: 14px; }
.stacked-label { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--muted); }
.stacked-label select { height: 48px; border-radius: 12px; font-size: 15px; color: var(--ink); }
.activity { display: flex; flex-direction: column; gap: 10px; }
.activity-lane { display: grid; grid-template-columns: 168px minmax(0, 1fr) 30px; gap: 14px; align-items: center; }
.activity-label { display: flex; flex-direction: column; min-width: 0; }
.activity-label strong { font-size: 14px; }
.activity-label span { font-size: 12px; color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.activity-track { position: relative; height: 22px; border-radius: 6px; background: var(--panel); overflow: hidden; }
.activity-track > span { position: absolute; top: 0; bottom: 0; min-width: 2px; border-radius: 4px; }
.bars { display: flex; align-items: flex-end; gap: 2px; height: 20px; }
.bars > span { width: 4px; border-radius: 1px; background: var(--well); }
.notice { font-size: 13px; color: var(--muted); }
.notice .link { border: 0; background: none; padding: 0; color: var(--focus); text-decoration: underline; text-underline-offset: 2px; }
.draft { display: flex; flex-direction: column; gap: 8px; padding-top: 20px; border-top: 1px solid var(--divider); }
.draft-caption { font-size: 13px; color: var(--muted); }
.draft-lines { list-style: none; margin: 0; padding: 0; max-height: 36vh; overflow-y: auto; display: flex; flex-direction: column; }
.draft-line { padding: 8px 0; display: flex; flex-direction: column; gap: 2px; }
.draft-line p { font-size: 15px; line-height: 1.55; color: var(--text); }

/* Progress, status, setup */
.progress { display: flex; flex-direction: column; gap: 12px; max-width: 520px; }
.progress > button { align-self: flex-start; }
.progress-row { display: flex; justify-content: space-between; gap: 12px; }
.stage { font-weight: 600; }
.track { height: 6px; border-radius: 999px; background: var(--well); overflow: hidden; }
.track > div { height: 100%; background: var(--inverse); transition: width 0.2s; }
.track.indeterminate > div { width: 30%; animation: slide 1.2s ease-in-out infinite; }
@keyframes slide { from { transform: translateX(-100%); } to { transform: translateX(340%); } }
@media (prefers-reduced-motion: reduce) { .track.indeterminate > div { animation: none; width: 100%; opacity: 0.4; } }
.status { display: flex; flex-direction: column; gap: 12px; max-width: 600px; }
.actions-row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
.speakers-select { display: inline-flex; gap: 8px; align-items: center; font-size: 13px; color: var(--muted); }
.speakers-select select { color: var(--ink); }
.setup { max-width: 560px; margin: 12vh auto 0; padding: 0 24px; display: flex; flex-direction: column; gap: 14px; }
.setup h1 { font-size: 32px; font-weight: 800; letter-spacing: -0.03em; }
.setup > button { align-self: flex-start; }
.downloads { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 12px; }
.download-row { display: flex; justify-content: space-between; gap: 12px; margin-bottom: 6px; font-size: 14px; }
.hint { font-size: 12px; color: var(--muted); }

/* Dialog and toast */
.overlay { position: fixed; inset: 0; z-index: 10; display: grid; place-items: center; background: rgb(0 0 0 / 0.4); }
.dialog { width: min(440px, 90vw); padding: 24px; border-radius: 16px; background: var(--dialog); box-shadow: var(--float); display: flex; flex-direction: column; gap: 12px; }
.dialog-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 8px; }
.toast { position: fixed; bottom: 16px; left: 50%; transform: translateX(-50%); z-index: 20; max-width: 80vw; padding: 10px 16px; border-radius: 12px; background: var(--inverse); color: var(--on-inverse); display: flex; gap: 12px; align-items: center; font-size: 14px; }
.toast-dismiss { border: 0; background: none; padding: 0; color: inherit; text-decoration: underline; }
```

- [ ] **Step 5: Update `strings.ts`**

Replace these entries (keys stay the same unless noted):

```ts
  record: "Record",
  recording: "Recording",
  stop: "Stop",
  draftCaption: "Live draft. The final transcript is made after you stop.",
  exportMenu: "Export",
  moreMenu: "More actions",
```

and in `pills`, `recording: "Live",`. Add after `notesHeadings: {...},`:

```ts
  notesEmpty: "Summary, decisions and action items from this transcript.",
  regenerateNotesLabel: "Regenerate notes",
  transcript: "Transcript",
  play: "Play",
  pause: "Pause",
  playbackPosition: "Playback position",
  ofTotal: (total: string) => ` of ${total}`,
  timeOf: (time: string, total: string) => `${time} of ${total}`,
  whoSpoke: "Who spoke when",
  whoIsTalking: "Who is talking",
  renameSpeaker: "Rename speaker",
  speakerCount: (n: number) => (n === 1 ? "1 speaker" : `${n} speakers`),
```

- [ ] **Step 6: Replace the simple components**

`PaneHeader.tsx`:

```tsx
import type { Meta } from "../api";
import { formatDateTime, formatDuration } from "../format";
import { S } from "../strings";

/** Title and meta row of a meeting; `extra` adds items such as the speaker count. */
export function PaneHeader({ meta, extra = [] }: { meta: Meta; extra?: string[] }) {
  const details = [formatDateTime(meta.created_at)];
  if (meta.duration_s > 0) details.push(formatDuration(meta.duration_s));
  if (meta.original_name) details.push(meta.original_name);
  if (meta.system_audio_file !== null) details.push(S.online);
  details.push(...extra);
  return (
    <div className="pane-title">
      <h1>{meta.title}</h1>
      <p className="meta-row">
        {details.map((d, i) => (
          <span key={i}>{d}</span>
        ))}
      </p>
    </div>
  );
}
```

`SpeakersSelect.tsx`: add the `stacked` prop and switch the label class:

```tsx
import { S } from "../strings";

const COUNTS = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

interface Props {
  value: number | null;
  onChange: (n: number | null) => void;
  /** Online meetings count only the remote participants, so one is a valid answer. */
  online?: boolean;
  /** Label above the select (recording page) instead of beside it. */
  stacked?: boolean;
}

/** `null` means automatic speaker count. */
export function SpeakersSelect({ value, onChange, online = false, stacked = false }: Props) {
  const counts = online ? COUNTS : COUNTS.slice(1);
  return (
    <label className={stacked ? "stacked-label" : "speakers-select"}>
      {online ? S.otherParticipants : S.speakers}
      <select value={value ?? ""} onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}>
        <option value="">{S.auto}</option>
        {counts.map((n) => (
          <option key={n} value={n}>
            {n}
          </option>
        ))}
      </select>
    </label>
  );
}
```

`Confirm.tsx`: keep the logic; replace the returned JSX with:

```tsx
    <div className="overlay" role="dialog" aria-modal="true" aria-label={title}>
      <div className="dialog">
        <h2 className="section-title">{title}</h2>
        <p className="muted">{body}</p>
        {children}
        <div className="dialog-actions">
          <button className="btn btn-secondary" onClick={onCancel} autoFocus={danger}>
            {S.cancel}
          </button>
          <button
            className={danger ? "btn btn-danger" : "btn btn-primary"}
            onClick={() => {
              setBusy(true);
              onConfirm();
            }}
            autoFocus={!danger}
            disabled={busy}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
```

`Toast.tsx`: change the button to `<button className="toast-dismiss" onClick={onClose}>`.

`ProgressPane.tsx`, replace the returned JSX:

```tsx
    <div className="pane-body">
      <PaneHeader meta={meta} />
      <div className="progress">
        {queued ? (
          <p>{S.queued}</p>
        ) : (
          <div className="progress-row">
            <span className="stage">{S.stages[progress?.stage ?? "load"] ?? progress?.stage}</span>
            {clips && <span className="muted num">{S.clips(clips.done, clips.total)}</span>}
          </div>
        )}
        <div className={clips ? "track" : "track indeterminate"}>
          <div style={clips ? { width: `${(100 * clips.done) / clips.total}%` } : undefined} />
        </div>
        {!queued && <p className="muted">{S.keepWorking}</p>}
        <button className="btn btn-secondary" onClick={onCancel}>
          {S.cancel}
        </button>
      </div>
    </div>
```

`StatusPane.tsx`, replace the returned JSX (logic and `describe` unchanged):

```tsx
    <div className="pane-body">
      <PaneHeader meta={meta} />
      <div className="status">
        <h2 className="section-title">{title}</h2>
        {body && <p className={meta.status === "failed" ? "error-text" : "muted"}>{body}</p>}
        <div className="actions-row">
          <SpeakersSelect value={speakers} onChange={setSpeakers} online={meta.system_audio_file !== null} />
          <button className="btn btn-primary" onClick={() => onTranscribe(speakers)}>
            {S.transcribe}
          </button>
          <button className="btn btn-secondary" onClick={() => setConfirmDelete(true)}>
            {S.delete}
          </button>
        </div>
      </div>
      {confirmDelete && (
        <Confirm
          title={S.confirmDeleteTitle}
          body={S.confirmDeleteBody}
          confirmLabel={S.delete}
          danger
          onConfirm={onDelete}
          onCancel={() => setConfirmDelete(false)}
        />
      )}
    </div>
```

`SetupScreen.tsx`, replace the returned JSX:

```tsx
    <div className="setup">
      <h1>{S.setupTitle}</h1>
      <p className="lead">{S.setupBody}</p>
      <ul className="downloads">
        {missing.map((m) => {
          const p = progress[m.key];
          return (
            <li key={m.key}>
              <div className="download-row">
                <span>{m.label}</span>
                <span className="muted num">{describe(p)}</span>
              </div>
              <div className="track">
                <div style={{ width: `${p?.total ? (100 * p.done) / p.total : 0}%` }} />
              </div>
            </li>
          );
        })}
      </ul>
      {error && <p className="error-text">{error}</p>}
      <button className="btn btn-primary" disabled={busy} onClick={start}>
        {error ? S.retry : S.download}
      </button>
      <p className="hint">{S.setupHint}</p>
    </div>
```

In `RecordingPane.tsx`, restyle the three small panes at the bottom of the file:

```tsx
/** A meeting stuck showing `recording` that isn't this session's active recording, e.g. after a webview reload. */
export function RecordingElsewhere({ meta, onStop }: { meta: Meta; onStop: () => void }) {
  return (
    <div className="pane-body">
      <PaneHeader meta={meta} />
      <div className="status">
        <p className="muted">{S.recordingElsewhere}</p>
        <div className="actions-row">
          <button className="btn btn-primary" onClick={onStop}>
            <span className="stop-mark">
              <Icon name="stop" size={14} />
            </span>
            {S.stop}
          </button>
        </div>
      </div>
    </div>
  );
}

export function MicBlocked({ onOpen, onDismiss }: { onOpen: () => void; onDismiss: () => void }) {
  return (
    <div className="pane-body">
      <div className="status">
        <h2 className="section-title">{S.micBlockedTitle}</h2>
        <p className="muted">{S.micBlockedBody}</p>
        <div className="actions-row">
          <button className="btn btn-primary" onClick={onOpen}>
            {S.openSettings}
          </button>
          <button className="btn btn-secondary" onClick={onDismiss}>
            {S.dismiss}
          </button>
        </div>
      </div>
    </div>
  );
}

export function SystemAudioBlocked({
  onOpen,
  onMicOnly,
  onDismiss,
}: {
  onOpen: () => void;
  onMicOnly: () => void;
  onDismiss: () => void;
}) {
  return (
    <div className="pane-body">
      <div className="status">
        <h2 className="section-title">{S.systemBlockedTitle}</h2>
        <p className="muted">{S.systemBlockedBody}</p>
        <div className="actions-row">
          <button className="btn btn-primary" onClick={onOpen}>
            {S.openSettings}
          </button>
          <button className="btn btn-secondary" onClick={onMicOnly}>
            {S.micOnly}
          </button>
          <button className="btn btn-secondary" onClick={onDismiss}>
            {S.dismiss}
          </button>
        </div>
      </div>
    </div>
  );
}
```

and add `import { Icon } from "./Icon";` to `RecordingPane.tsx`.

In `App.tsx`, change the empty pane to:

```tsx
    pane = <p className="empty lead">{S.empty}</p>;
```

- [ ] **Step 7: Type check, test, build**

Run: `cd app && npm run typecheck && npm test && npm run build`
Expected: no `tsc` output; tests pass; Vite lists `dist/assets/plus-jakarta-sans-latin-wght-normal-*.woff2` among the output files.

- [ ] **Step 8: Commit**

```bash
git add app/src/assets app/src/styles.css app/src/strings.ts app/src/App.tsx app/src/components/Icon.tsx app/src/components/InlineInput.tsx app/src/components/PaneHeader.tsx app/src/components/Confirm.tsx app/src/components/Toast.tsx app/src/components/SpeakersSelect.tsx app/src/components/ProgressPane.tsx app/src/components/StatusPane.tsx app/src/components/SetupScreen.tsx app/src/components/RecordingPane.tsx app/src/components/TranscriptPane.tsx
git commit -m "feat(app): Ribbon visual system: bundled font, light and dark tokens, icons"
```

- [ ] **Step 9: Visual pass (controller)**

Run `cd app && npm run tauri dev`. Open a failed or cancelled meeting and the progress pane of a running job. Check the heading sizes, the buttons and the font (the "g" and "y" of Plus Jakarta Sans have open tails, unlike SF Pro). Switch macOS to dark mode and check the same panes.

---

### Task 4: Sidebar with day groups and speaker strips

**Files:**
- Replace: `app/src/components/Sidebar.tsx`
- Modify: `app/src/App.tsx`

- [ ] **Step 1: Replace `Sidebar.tsx`**

```tsx
import type { JobProgress, Meta, RecordingMode } from "../api";
import { formatDuration } from "../format";
import { groupMeetings, timeLabel } from "../lib/groups";
import { speakerColor, stripRuns, type Strip } from "../lib/timeline";
import { S } from "../strings";
import { Icon } from "./Icon";

interface Props {
  meetings: Meta[];
  selected: string | null;
  recording: boolean;
  mode: RecordingMode;
  progress: Record<string, JobProgress>;
  strips: Record<string, Strip>;
  onSelect: (id: string) => void;
  onModeChange: (mode: RecordingMode) => void;
  onRecord: () => void;
  onImport: () => void;
}

const MODES: { mode: RecordingMode; label: string }[] = [
  { mode: "in-person", label: S.inPerson },
  { mode: "online", label: S.online },
];

export function Sidebar({ meetings, selected, recording, mode, progress, strips, onSelect, onModeChange, onRecord, onImport }: Props) {
  const now = new Date();
  return (
    <aside className="sidebar">
      <div className="sidebar-actions">
        <button className="record-btn" onClick={onRecord} disabled={recording}>
          <Icon name="record" />
          {recording ? S.recording : S.record}
        </button>
        <div className="segmented" role="group" aria-label={S.recordingMode}>
          {MODES.map((m) => (
            <button key={m.mode} aria-pressed={mode === m.mode} disabled={recording} onClick={() => onModeChange(m.mode)}>
              {m.label}
            </button>
          ))}
        </div>
        <button className="import-btn" onClick={onImport}>
          <Icon name="import" />
          {S.importFile}
        </button>
      </div>
      <nav className="groups" aria-label={S.meetings}>
        {meetings.length === 0 && <p className="no-meetings">{S.noMeetings}</p>}
        {groupMeetings(meetings, now).map((group) => (
          <section key={group.label} className="group">
            <h2>{group.label}</h2>
            {group.items.map((m) => (
              <button
                key={m.id}
                className="meeting"
                aria-current={m.id === selected ? "true" : undefined}
                onClick={() => onSelect(m.id)}
              >
                <span className="meeting-title">{m.title}</span>
                <span className="meeting-sub">
                  <span className="meeting-time">{timeLabel(m.created_at, now)}</span>
                  <MeetingStrip meta={m} progress={progress[m.id]} strip={strips[m.id]} />
                  <StatusText meta={m} progress={progress[m.id]} />
                </span>
              </button>
            ))}
          </section>
        ))}
      </nav>
    </aside>
  );
}

const percent = (p: JobProgress | undefined) => (p && p.total > 0 ? (100 * p.done) / p.total : null);

function MeetingStrip({ meta, progress, strip }: { meta: Meta; progress: JobProgress | undefined; strip: Strip | undefined }) {
  let parts: { width: number; color: string }[] = [];
  if (meta.status === "recording") parts = [{ width: 100, color: "var(--record-mark)" }];
  else if (meta.status === "transcribing") parts = [{ width: percent(progress) ?? 0, color: "var(--inverse)" }];
  else if (meta.status === "ready" && strip)
    parts = stripRuns(strip).map((r) => ({ width: r.width, color: r.index === null ? "transparent" : speakerColor(r.index) }));
  return (
    <span className="strip" aria-hidden="true">
      {parts.map((p, i) => (
        <span key={i} style={{ width: `${p.width}%`, background: p.color }} />
      ))}
    </span>
  );
}

function StatusText({ meta, progress }: { meta: Meta; progress: JobProgress | undefined }) {
  switch (meta.status) {
    case "ready":
      return <span className="meeting-status">{meta.duration_s > 0 ? formatDuration(meta.duration_s) : ""}</span>;
    case "transcribing": {
      const p = percent(progress);
      return <span className="meeting-status">{p === null ? "…" : `${Math.floor(p)}%`}</span>;
    }
    case "recording":
      return <span className="meeting-status live">{S.pills.recording}</span>;
    case "failed":
      return <span className="meeting-status alert">{S.pills.failed}</span>;
    default:
      return <span className="meeting-status">{S.pills[meta.status]}</span>;
  }
}
```

- [ ] **Step 2: Load strips in `App.tsx`**

Add the import:

```tsx
import type { Strip } from "./lib/timeline";
```

In `Main`, after the `mode` state:

```tsx
  const [strips, setStrips] = useState<Record<string, Strip>>({});
```

After `const fail = ...`:

```tsx
  // Strips change when a transcript is (re)made or a segment moves to another speaker.
  const loadStrips = () => {
    api.meetingStrips().then(setStrips).catch(fail);
  };
```

Change the first `useEffect` to:

```tsx
  useEffect(() => {
    api.listMeetings().then(setMeetings).catch(fail);
    loadStrips();
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
```

In the `meetingUpdated` handler, after the `queued` branch:

```tsx
    if (meta.status === "ready") loadStrips();
```

Pass `strips={strips}` to `<Sidebar>`.

- [ ] **Step 3: Type check and build**

Run: `cd app && npm run typecheck && npm test && npm run build`
Expected: clean.

- [ ] **Step 4: Commit**

```bash
git add app/src/components/Sidebar.tsx app/src/App.tsx
git commit -m "feat(app): sidebar groups meetings by day and shows speaker strips"
```

- [ ] **Step 5: Visual pass (controller)**

`npm run tauri dev`: meetings sit under Today / Yesterday / Previous 7 days / month headers; finished meetings show coloured strips; a transcribing meeting shows its percentage and a dark bar; Record turns into a disabled "Recording" while recording, and the meeting shows "Live".

---

### Task 5: Meeting page: speaker lanes, player and transcript

**Files:**
- Create: `app/src/components/SpeakerLanes.tsx`
- Replace: `app/src/components/TranscriptPane.tsx`
- Modify: `app/src/App.tsx` (pass `onSegmentsChanged`)

- [ ] **Step 1: Create `SpeakerLanes.tsx`**

```tsx
import { useState, type KeyboardEvent, type MouseEvent } from "react";
import type { Segment, Speaker } from "../api";
import { formatTimestamp } from "../format";
import { lanes, meetingLength, speakerColor, ticks } from "../lib/timeline";
import { S } from "../strings";
import { Icon } from "./Icon";
import { InlineInput } from "./InlineInput";

const SEEK_STEP_S = 5;

interface Props {
  speakers: Speaker[];
  segments: Segment[];
  duration: number;
  current: number;
  playing: boolean;
  onToggle: () => void;
  onSeek: (t: number) => void;
  onRename: (label: string, name: string) => void;
}

/** Play/pause, one lane per speaker over the meeting's time line, and the playhead. */
export function SpeakerLanes({ speakers, segments, duration, current, playing, onToggle, onSeek, onRename }: Props) {
  const [editing, setEditing] = useState<string | null>(null);
  const total = meetingLength(segments, duration);
  const rows = lanes(segments, speakers.map((s) => s.label), total);
  const clamp = (t: number) => Math.min(total, Math.max(0, t));
  const position = total > 0 ? (100 * clamp(current)) / total : 0;

  function seekToPointer(e: MouseEvent<HTMLDivElement>) {
    const box = e.currentTarget.getBoundingClientRect();
    onSeek(clamp(((e.clientX - box.left) / box.width) * total));
  }

  function seekByKey(e: KeyboardEvent<HTMLDivElement>) {
    const targets: Record<string, number> = {
      ArrowLeft: current - SEEK_STEP_S,
      ArrowRight: current + SEEK_STEP_S,
      Home: 0,
      End: total,
    };
    if (!(e.key in targets)) return;
    e.preventDefault();
    onSeek(clamp(targets[e.key]));
  }

  return (
    <section className="player" aria-label={S.whoSpoke}>
      <div className="player-bar">
        <button className="play-btn" aria-label={playing ? S.pause : S.play} onClick={onToggle}>
          <Icon name={playing ? "pause" : "play"} size={14} />
        </button>
        <span>
          <strong>{formatTimestamp(current)}</strong>
          <span className="muted">{S.ofTotal(formatTimestamp(total))}</span>
        </span>
      </div>
      <div className="lanes">
        <div className="lane-names">
          {speakers.map((speaker, i) =>
            editing === speaker.label ? (
              <InlineInput
                key={speaker.label}
                initial={speaker.name}
                className="lane-input"
                onDone={(name) => {
                  setEditing(null);
                  if (name !== speaker.name) onRename(speaker.label, name);
                }}
              />
            ) : (
              <button key={speaker.label} className="lane-name" title={S.renameSpeaker} onClick={() => setEditing(speaker.label)}>
                <strong>{speaker.name}</strong>
                <span className="share">{rows[i].share}%</span>
              </button>
            ),
          )}
        </div>
        <div
          className="lane-tracks"
          role="slider"
          tabIndex={0}
          aria-label={S.playbackPosition}
          aria-valuemin={0}
          aria-valuemax={Math.round(total)}
          aria-valuenow={Math.round(clamp(current))}
          aria-valuetext={S.timeOf(formatTimestamp(current), formatTimestamp(total))}
          onClick={seekToPointer}
          onKeyDown={seekByKey}
        >
          {rows.map((lane) => (
            <div key={lane.label} className="lane-track">
              {lane.spans.map((s, j) => (
                <span key={j} style={{ left: `${s.left}%`, width: `${s.width}%`, background: speakerColor(lane.index) }} />
              ))}
            </div>
          ))}
          <span className="playhead" style={{ left: `${position}%` }} />
        </div>
      </div>
      <div className="ticks" aria-hidden="true">
        {ticks(total).map((t) => (
          <span key={t} style={{ left: `${(100 * t) / total}%` }}>
            {formatTimestamp(t)}
          </span>
        ))}
      </div>
    </section>
  );
}
```

- [ ] **Step 2: Replace `TranscriptPane.tsx`**

```tsx
import { useEffect, useRef, useState, type ReactNode } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { api, type ExportFormat, type MeetingDetail, type Meta } from "../api";
import { formatTimestamp } from "../format";
import { currentIndex, speakerColor } from "../lib/timeline";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { Icon } from "./Icon";
import { InlineInput } from "./InlineInput";
import { NotesPanel } from "./NotesPanel";
import { PaneHeader } from "./PaneHeader";
import { SpeakerLanes } from "./SpeakerLanes";
import { SpeakersSelect } from "./SpeakersSelect";

const EXPORTS: { format: ExportFormat; label: string; ext: string }[] = [
  { format: "markdown", label: S.exportMarkdown, ext: "md" },
  { format: "docx", label: S.exportWord, ext: "docx" },
  { format: "json", label: S.exportJson, ext: "json" },
];
const NEW_SPEAKER = "__new__";

interface Props {
  meta: Meta;
  onError: (e: unknown) => void;
  onNotice: (message: string) => void;
  onTranscribe: (numSpeakers: number | null) => void;
  onDelete: () => void;
  onRenamed: (meta: Meta) => void;
  /** A segment moved to another speaker, so the sidebar strip changed. */
  onSegmentsChanged: () => void;
}

export function TranscriptPane({ meta, onError, onNotice, onTranscribe, onDelete, onRenamed, onSegmentsChanged }: Props) {
  const [detail, setDetail] = useState<MeetingDetail | null>(null);
  const [dialog, setDialog] = useState<"retranscribe" | "delete" | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [speakers, setSpeakers] = useState<number | null>(meta.num_speakers);
  const [current, setCurrent] = useState(0);
  const [playing, setPlaying] = useState(false);
  const audio = useRef<HTMLAudioElement>(null);

  // `meta` changes whenever the backend reports an update, e.g. after "Transcribe again".
  useEffect(() => {
    api.getMeeting(meta.id).then(setDetail).catch(onError);
  }, [meta]); // eslint-disable-line react-hooks/exhaustive-deps

  const transcript = detail?.transcript;
  if (!detail || !transcript) return null;
  const id = meta.id;
  const colorOf = new Map(detail.speakers.map((s, i) => [s.label, speakerColor(i)]));
  // Nothing is highlighted until playback has started.
  const playingIndex = current > 0 || playing ? currentIndex(transcript.segments, current) : -1;

  const update = (request: Promise<MeetingDetail>) => request.then(setDetail).catch(onError);

  function seek(t: number) {
    const player = audio.current;
    if (!player) return;
    player.currentTime = t;
    setCurrent(t);
  }

  function play(start: number) {
    seek(start);
    audio.current?.play().catch(() => {});
  }

  function toggle() {
    const player = audio.current;
    if (!player) return;
    if (player.paused) player.play().catch(() => {});
    else player.pause();
  }

  async function exportAs(format: ExportFormat, ext: string) {
    const fileName = meta.title.replace(/[/:]/g, "-");
    const path = await save({ defaultPath: `${fileName}.${ext}`, filters: [{ name: format, extensions: [ext] }] });
    if (!path) return;
    try {
      await api.exportMeeting(id, format, path);
      onNotice(S.exported(path));
    } catch (e) {
      onError(e);
    }
  }

  async function renameMeeting(title: string) {
    setRenaming(false);
    if (!title.trim() || title === meta.title) return;
    try {
      onRenamed(await api.renameMeeting(id, title));
    } catch (e) {
      onError(e);
    }
  }

  return (
    <div className="pane-body">
      <header className="pane-header">
        {renaming ? (
          <InlineInput initial={meta.title} className="title-input" onDone={renameMeeting} />
        ) : (
          <PaneHeader meta={meta} extra={[S.speakerCount(detail.speakers.length)]} />
        )}
        <div className="header-actions">
          <Menu
            summaryClass="btn btn-secondary"
            summary={
              <>
                <Icon name="export" />
                {S.exportMenu}
              </>
            }
          >
            {EXPORTS.map((x) => (
              <button key={x.format} onClick={() => exportAs(x.format, x.ext)}>
                {x.label}
              </button>
            ))}
          </Menu>
          <Menu summaryClass="icon-btn" label={S.moreMenu} summary={<Icon name="more" />}>
            <button onClick={() => setRenaming(true)}>{S.renameMeeting}</button>
            <button onClick={() => setDialog("retranscribe")}>{S.transcribeAgain}</button>
            <button className="danger-item" onClick={() => setDialog("delete")}>
              {S.delete}
            </button>
          </Menu>
        </div>
      </header>
      {meta.error && <p className="muted">{meta.error}</p>}

      <audio
        ref={audio}
        src={convertFileSrc(detail.audio_path)}
        preload="metadata"
        onTimeUpdate={(e) => setCurrent(e.currentTarget.currentTime)}
        onPlay={() => setPlaying(true)}
        onPause={() => setPlaying(false)}
        onEnded={() => setPlaying(false)}
      />
      <SpeakerLanes
        speakers={detail.speakers}
        segments={transcript.segments}
        duration={transcript.audio.duration_s}
        current={current}
        playing={playing}
        onToggle={toggle}
        onSeek={seek}
        onRename={(label, name) => update(api.renameSpeaker(id, label, name))}
      />

      <div className="columns">
        <NotesPanel
          id={id}
          stored={detail.notes}
          onError={onError}
          onChange={(notes) => setDetail((d) => d && { ...d, notes })}
        />
        <section className="transcript" aria-label={S.transcript}>
          <h2 className="section-title">{S.transcript}</h2>
          <ol className="segments">
            {transcript.segments.map((seg, i) => (
              <li key={i} className={i === playingIndex ? "segment current" : "segment"}>
                <button className="timestamp" title={S.playFrom(formatTimestamp(seg.start))} onClick={() => play(seg.start)}>
                  {formatTimestamp(seg.start)}
                </button>
                <div className="segment-body">
                  <span className="speaker-line">
                    <span className="dot" style={{ background: colorOf.get(seg.speaker) }} aria-hidden="true" />
                    <select
                      className="speaker-select"
                      aria-label={S.speakerFor(formatTimestamp(seg.start))}
                      value={seg.speaker}
                      onChange={(e) =>
                        update(api.moveSegment(id, i, e.target.value === NEW_SPEAKER ? null : e.target.value)).then(onSegmentsChanged)
                      }
                    >
                      {detail.speakers.map((s) => (
                        <option key={s.label} value={s.label}>
                          {s.name}
                        </option>
                      ))}
                      <option value={NEW_SPEAKER}>{S.newSpeaker}</option>
                    </select>
                  </span>
                  <div
                    key={seg.text}
                    className="segment-text"
                    contentEditable="plaintext-only"
                    suppressContentEditableWarning
                    spellCheck={false}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        // plaintext-only still inserts a newline on Enter without this.
                        e.preventDefault();
                        if (!e.shiftKey) e.currentTarget.blur();
                      } else if (e.key === "Escape") {
                        // Safe because the div is keyed on seg.text: this node either never
                        // needs a further in-place text update (same key), or gets torn down
                        // entirely on the next real change (different key, full remount).
                        e.currentTarget.textContent = seg.text;
                        e.currentTarget.blur();
                      }
                    }}
                    onBlur={(e) => {
                      const text = (e.currentTarget.textContent ?? "").trim();
                      if (text !== seg.text) update(api.editSegmentText(id, i, text));
                    }}
                  >
                    {seg.text}
                  </div>
                </div>
              </li>
            ))}
          </ol>
        </section>
      </div>

      {dialog === "retranscribe" && (
        <Confirm
          title={S.confirmRetranscribeTitle}
          body={S.confirmRetranscribeBody}
          confirmLabel={S.transcribeAgain}
          onConfirm={() => {
            setDialog(null);
            onTranscribe(speakers);
          }}
          onCancel={() => setDialog(null)}
        >
          <SpeakersSelect value={speakers} onChange={setSpeakers} online={meta.system_audio_file !== null} />
        </Confirm>
      )}
      {dialog === "delete" && (
        <Confirm
          title={S.confirmDeleteTitle}
          body={S.confirmDeleteBody}
          confirmLabel={S.delete}
          danger
          onConfirm={onDelete}
          onCancel={() => setDialog(null)}
        />
      )}
    </div>
  );
}

/** Dropdown on a native <details>; picking an item closes it. */
function Menu({ summary, summaryClass, label, children }: { summary: ReactNode; summaryClass: string; label?: string; children: ReactNode }) {
  const ref = useRef<HTMLDetailsElement>(null);
  return (
    <details
      className="menu"
      ref={ref}
      onClick={(e) => {
        if ((e.target as HTMLElement).tagName === "BUTTON") ref.current?.removeAttribute("open");
      }}
    >
      <summary className={summaryClass} aria-label={label}>
        {summary}
      </summary>
      <div className="menu-items">{children}</div>
    </details>
  );
}
```

- [ ] **Step 3: Pass the callback in `App.tsx`**

In the `<TranscriptPane ... />` props add:

```tsx
        onSegmentsChanged={loadStrips}
```

- [ ] **Step 4: Type check and build**

Run: `cd app && npm run typecheck && npm test && npm run build`
Expected: clean.

- [ ] **Step 5: Commit**

```bash
git add app/src/components/SpeakerLanes.tsx app/src/components/TranscriptPane.tsx app/src/App.tsx
git commit -m "feat(app): speaker lanes with playhead replace the audio bar; transcript follows playback"
```

- [ ] **Step 6: Visual pass (controller)**

`npm run tauri dev`, open a finished meeting: play/pause; click a lane to seek; Tab to the lanes and use Left/Right/Home/End; the playhead and the highlighted segment move together; a timestamp plays from there; rename a speaker from its lane; move a segment to another and to a new speaker (lanes and sidebar strip update); rename the meeting from More; the Export and More menus open and close.

---

### Task 6: Notes column

**Files:**
- Replace: `app/src/components/NotesPanel.tsx`
- Modify: `app/src/components/TranscriptPane.tsx` (pass `speakers`)

- [ ] **Step 1: Replace `NotesPanel.tsx`**

```tsx
import { useRef, useState } from "react";
import { api, type Notes, type NotesLang, type Speaker, type StoredNotes } from "../api";
import { ownerIndex, speakerColor } from "../lib/timeline";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { Icon } from "./Icon";

interface Props {
  id: string;
  stored: StoredNotes | null;
  /** Owners named like a speaker get that speaker's colour. */
  speakers: Speaker[];
  onError: (e: unknown) => void;
  onChange: (stored: StoredNotes) => void;
}

/** Generate, show and edit a meeting's notes (meeting-notes spec §4.4). */
export function NotesPanel({ id, stored, speakers, onError, onChange }: Props) {
  const [lang, setLang] = useState<NotesLang>(stored?.notes.lang ?? "id");
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  // Saves still in flight count as edits, so Regenerate right after an edit still asks first.
  const saving = useRef(0);

  async function generate() {
    setConfirming(false);
    setBusy(true);
    try {
      onChange(await api.generateNotes(id, lang));
    } catch (e) {
      onError(e);
    }
    setBusy(false);
  }

  const save = (notes: Notes) => {
    saving.current += 1;
    api
      .saveNotes(id, notes)
      .then(onChange)
      .catch(onError)
      .finally(() => (saving.current -= 1));
  };

  return (
    <section className="notes" aria-label={S.notes}>
      <div className="section-head">
        <h2 className="section-title">{S.notes}</h2>
        <div className="section-tools">
          <select aria-label={S.notesLanguage} value={lang} disabled={busy} onChange={(e) => setLang(e.target.value as NotesLang)}>
            <option value="id">{S.notesLangs.id}</option>
            <option value="en">{S.notesLangs.en}</option>
          </select>
          {stored ? (
            <button
              className="icon-btn small"
              aria-label={S.regenerateNotesLabel}
              title={S.regenerateNotesLabel}
              disabled={busy}
              onClick={() => (stored.edited || saving.current > 0 ? setConfirming(true) : generate())}
            >
              <Icon name="regenerate" size={14} />
            </button>
          ) : (
            <button className="btn btn-primary" disabled={busy} onClick={generate}>
              {busy ? S.generatingNotes : S.generateNotes}
            </button>
          )}
        </div>
      </div>
      {!stored && !busy && <p className="notes-hint">{S.notesEmpty}</p>}
      {stored && busy && <p className="notes-hint">{S.generatingNotes}</p>}
      {stored && !busy && <NotesBody notes={stored.notes} names={speakers.map((s) => s.name)} onSave={save} />}
      {confirming && (
        <Confirm
          title={S.confirmRegenerateTitle}
          body={S.confirmRegenerateBody}
          confirmLabel={S.regenerateNotes}
          onConfirm={generate}
          onCancel={() => setConfirming(false)}
        />
      )}
    </section>
  );
}

/** Replaces item `i`, or removes it when `value` is null. */
function replaced<T>(list: T[], i: number, value: T | null): T[] {
  return value === null ? list.filter((_, j) => j !== i) : list.map((x, j) => (j === i ? value : x));
}

const initial = (owner: string | null) => (owner?.trim()[0] ?? "").toUpperCase();

function NotesBody({ notes, names, onSave }: { notes: Notes; names: string[]; onSave: (notes: Notes) => void }) {
  const h = S.notesHeadings[notes.lang];
  return (
    <>
      <p className="notes-lead">
        <Editable text={notes.summary} placeholder={h.summary} onSave={(summary) => onSave({ ...notes, summary })} />
      </p>

      {notes.decisions.length > 0 && (
        <div className="notes-block">
          <h3>{h.decisions}</h3>
          <ul>
            {notes.decisions.map((d, i) => (
              <li key={i}>
                <Editable text={d} onSave={(t) => onSave({ ...notes, decisions: replaced(notes.decisions, i, t || null) })} />
              </li>
            ))}
          </ul>
        </div>
      )}

      {notes.action_items.length > 0 && (
        <div className="notes-block">
          <h3>{h.actions}</h3>
          <ul className="action-items">
            {notes.action_items.map((a, i) => {
              const set = (item: typeof a | null) => onSave({ ...notes, action_items: replaced(notes.action_items, i, item) });
              const who = ownerIndex(a.owner, names);
              return (
                <li key={i} className="action-item">
                  <span
                    className={who === null ? "avatar unknown" : "avatar"}
                    style={who === null ? undefined : { background: speakerColor(who) }}
                    aria-hidden="true"
                  >
                    {initial(a.owner)}
                  </span>
                  <span className="action-body">
                    <Editable text={a.task} onSave={(task) => set(task ? { ...a, task } : null)} />
                    <span className="action-meta">
                      <Editable text={a.owner ?? ""} placeholder={S.notesOwner} onSave={(owner) => set({ ...a, owner: owner || null })} />
                      {", "}
                      <Editable text={a.due ?? ""} placeholder={S.notesDue} onSave={(due) => set({ ...a, due: due || null })} />
                    </span>
                  </span>
                </li>
              );
            })}
          </ul>
        </div>
      )}

      {notes.topics.length > 0 && (
        <div className="notes-block">
          <h3>{h.topics}</h3>
          {notes.topics.map((t, i) => {
            const set = (topic: typeof t | null) => onSave({ ...notes, topics: replaced(notes.topics, i, topic) });
            return (
              <div key={i} className="notes-topic">
                <Editable className="topic-title" text={t.title} onSave={(title) => set(title ? { ...t, title } : null)} />
                <ul>
                  {t.points.map((p, j) => (
                    <li key={j}>
                      <Editable text={p} onSave={(point) => set({ ...t, points: replaced(t.points, j, point || null) })} />
                    </li>
                  ))}
                </ul>
              </div>
            );
          })}
        </div>
      )}
    </>
  );
}

/** Text edited in place: Enter or blur saves the trimmed text, Escape restores it. */
function Editable({ text, placeholder, className, onSave }: { text: string; placeholder?: string; className?: string; onSave: (text: string) => void }) {
  return (
    <span
      // Keyed on the text so an outside change remounts the node instead of fighting the edit.
      key={text}
      className={className ? `editable ${className}` : "editable"}
      contentEditable="plaintext-only"
      suppressContentEditableWarning
      spellCheck={false}
      data-placeholder={placeholder}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          e.currentTarget.blur();
        } else if (e.key === "Escape") {
          e.currentTarget.textContent = text;
          e.currentTarget.blur();
        }
      }}
      onBlur={(e) => {
        const value = (e.currentTarget.textContent ?? "").trim();
        if (value !== text) onSave(value);
      }}
    >
      {text}
    </span>
  );
}
```

- [ ] **Step 2: Pass speakers in `TranscriptPane.tsx`**

In `<NotesPanel ... />` add `speakers={detail.speakers}`.

- [ ] **Step 3: Type check and build**

Run: `cd app && npm run typecheck && npm test && npm run build`
Expected: clean.

- [ ] **Step 4: Commit**

```bash
git add app/src/components/NotesPanel.tsx app/src/components/TranscriptPane.tsx
git commit -m "feat(app): notes column with speaker-coloured action item owners"
```

- [ ] **Step 5: Visual pass (controller)**

A meeting without notes shows the hint and "Generate notes"; generating shows "Generating notes…"; the summary reads as a lead paragraph; owners named like a speaker get that speaker's colour, others a grey circle; editing a field and pressing Regenerate asks for confirmation; Markdown export still contains the notes. At a window about 1000px wide, notes and transcript sit side by side. At 800px they stack.

---

### Task 7: Recording page with activity lanes

**Files:**
- Modify: `app/src/components/RecordingPane.tsx` (replace `RecordingPane` and remove `Meter`; the three small panes from Task 3 stay)
- Modify: `app/src/App.tsx` (pass `title`)

- [ ] **Step 1: Replace `RecordingPane` and drop `Meter`**

Imports at the top of `RecordingPane.tsx`:

```tsx
import { useEffect, useRef, useState } from "react";
import { events, type DraftLine, type Meta, type Track } from "../api";
import { formatClock } from "../format";
import { activitySpans, addSample, litBars } from "../lib/activity";
import { speakerColor } from "../lib/timeline";
import { S } from "../strings";
import { useEvent } from "../useEvent";
import { Icon } from "./Icon";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";
```

Replace `Props`, the `RecordingPane` function and `Meter` with:

```tsx
interface Props {
  title: string;
  device: string;
  systemDevice: string | null;
  live: boolean;
  startedAt: number;
  speakers: number | null;
  onSpeakersChange: (n: number | null) => void;
  onStop: (numSpeakers: number | null) => void;
  onOpenSystemSettings: () => void;
}

/** A silent system track can't be told apart from a denied one, so only hint after a while. */
const NO_SYSTEM_AUDIO_HINT_MS = 5000;
const BAR_HEIGHTS = [6, 9, 12, 15, 18];
/** Colour index per track: the owner's mic first, the others second (spec §4.2). */
const TRACK_COLOR: Record<Track, number> = { mic: 0, system: 1 };

export function RecordingPane({
  title,
  device,
  systemDevice,
  live,
  startedAt,
  speakers,
  onSpeakersChange,
  onStop,
  onOpenSystemSettings,
}: Props) {
  const online = systemDevice !== null;
  const [now, setNow] = useState(Date.now());
  const [levels, setLevels] = useState<Record<Track, number>>({ mic: 0, system: 0 });
  const [buckets, setBuckets] = useState<Record<Track, number[]>>({ mic: [], system: [] });
  const [lines, setLines] = useState<DraftLine[]>([]);
  const [draftFailing, setDraftFailing] = useState(false);
  const [systemHeard, setSystemHeard] = useState(false);
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(timer);
  }, []);
  useEffect(() => {
    if (list.current) list.current.scrollTop = list.current.scrollHeight;
  }, [lines]);
  useEvent(events.recordingLevel, ({ track, rms }) => {
    if (track === "system" && rms > 0) setSystemHeard(true); // a tap switched off in Settings sends exact zeros
    setLevels((l) => ({ ...l, [track]: rms }));
    setBuckets((b) => ({ ...b, [track]: addSample(b[track], (Date.now() - startedAt) / 1000, rms) }));
  });
  useEvent(events.liveDraft, (line) => {
    setDraftFailing(false);
    setLines((all) => [...all, line]);
  });
  useEvent(events.liveDraftError, () => setDraftFailing(true));

  const elapsed = (now - startedAt) / 1000;
  const tracks: { track: Track; name: string; device: string }[] = online
    ? [
        { track: "mic", name: S.owner, device },
        { track: "system", name: S.others, device: systemDevice },
      ]
    : [{ track: "mic", name: S.mic, device }];

  return (
    <div className="recording">
      <div className="recording-inner">
        <div className="recording-head">
          <div>
            <p className="recording-title">
              <span className="rec-dot" aria-hidden="true" />
              {title}
            </p>
            <p className="timer">{formatClock(elapsed)}</p>
          </div>
          <div className="recording-controls">
            <SpeakersSelect value={speakers} onChange={onSpeakersChange} online={online} stacked />
            <button className="btn btn-primary btn-large" onClick={() => onStop(speakers)}>
              <span className="stop-mark">
                <Icon name="stop" size={14} />
              </span>
              {S.stop}
            </button>
          </div>
        </div>

        <section className="activity" aria-label={S.whoIsTalking}>
          {tracks.map((t) => {
            const color = speakerColor(TRACK_COLOR[t.track]);
            const lit = litBars(levels[t.track]);
            return (
              <div key={t.track} className="activity-lane">
                <span className="activity-label">
                  <strong>{t.name}</strong>
                  <span>{t.device}</span>
                </span>
                <div className="activity-track">
                  {activitySpans(buckets[t.track], elapsed).map((s, i) => (
                    <span key={i} style={{ left: `${s.left}%`, width: `${s.width}%`, background: color }} />
                  ))}
                </div>
                <span className="bars" aria-hidden="true">
                  {BAR_HEIGHTS.map((h, i) => (
                    <span key={h} style={{ height: h, background: i < lit ? color : undefined }} />
                  ))}
                </span>
              </div>
            );
          })}
        </section>

        {online && !systemHeard && now - startedAt > NO_SYSTEM_AUDIO_HINT_MS && (
          <p className="notice">
            {S.noSystemAudioYet}{" "}
            <button className="link" onClick={onOpenSystemSettings}>
              {S.openSettings}
            </button>
          </p>
        )}
        <p className="notice">{S.notice}</p>

        {live && (
          <section className="draft">
            <p className={draftFailing ? "draft-caption error-text" : "draft-caption"}>
              {draftFailing ? S.draftUnavailable : S.draftCaption}
            </p>
            <ul ref={list} className="draft-lines" aria-live="polite">
              {lines.map((line, i) => (
                <li key={i} className="draft-line">
                  {online && (
                    <span className="speaker-line">
                      <span className="dot" style={{ background: speakerColor(TRACK_COLOR[line.track]) }} aria-hidden="true" />
                      <strong>{line.track === "mic" ? S.owner : S.others}</strong>
                    </span>
                  )}
                  <p>{line.text}</p>
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>
    </div>
  );
}
```

`Meta` and `PaneHeader` stay imported for `RecordingElsewhere`.

- [ ] **Step 2: Pass the title in `App.tsx`**

In `<RecordingPane ... />` add `title={meta.title}`.

- [ ] **Step 3: Type check and build**

Run: `cd app && npm run typecheck && npm test && npm run build`
Expected: clean.

- [ ] **Step 4: Commit**

```bash
git add app/src/components/RecordingPane.tsx app/src/App.tsx
git commit -m "feat(app): recording page with live activity lanes and signal bars"
```

- [ ] **Step 5: Visual pass (controller)**

Record in person: one "Mic" lane fills while you talk and stays empty while silent; the bars move. Record online with a video playing: two lanes. Leave system audio silent for 5 s: the hint appears. Stop: the meeting goes to transcribing. If the lanes fill during silence or stay empty during speech, adjust `ACTIVE_RMS` in `lib/activity.ts` and its test, and note the value in the spec.

---

### Task 8: Window size, spec as built, full check

**Files:**
- Modify: `app/src-tauri/tauri.conf.json`
- Modify: `docs/superpowers/specs/2026-10-03-ui-redesign-design.md`

- [ ] **Step 1: Default window 1280×800**

In `tauri.conf.json`, `app.windows[0]`: `"width": 1280`, `"height": 800` (minimum stays 800×500).

- [ ] **Step 2: Full automated check**

```bash
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
cd app && npm test && npm run typecheck && npm run build
```

Expected: all Rust tests pass, no clippy warnings, Node tests pass, `tsc` silent, Vite build succeeds.

- [ ] **Step 3: Build the debug app**

```bash
cd app && npm run tauri build -- --debug
```

Expected: `Meeting Annotator.app` under `target/debug/bundle/macos/`. The rebuild resets the system-audio permission. Remove and re-allow it in System Settings before the online check.

- [ ] **Step 4: Manual check with the user (spec §9)**

Walk through spec §9 steps 1 to 8 in the built app, in light and dark mode, with Wi-Fi off for step 1. Record the results.

- [ ] **Step 5: Mark the spec as built**

Set `**Status:** Implemented` and add a section `## 11. As built` with: the manual check results (date, which meetings), any tuned `ACTIVE_RMS`, and any difference from this plan.

- [ ] **Step 6: Commit**

```bash
git add app/src-tauri/tauri.conf.json docs/superpowers/specs/2026-10-03-ui-redesign-design.md
git commit -m "docs: UI redesign as built and checked in the app"
```
