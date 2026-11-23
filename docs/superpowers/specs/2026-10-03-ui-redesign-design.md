# App UI redesign ("Ribbon")

**Date:** 2026-10-03
**Status:** Implemented (checked in the app 2026-10-04), plan `plans/2026-10-03-ui-redesign.md`
**Builds on:** `2026-09-27-desktop-app-design.md` (panes, library, commands), `2026-09-27-online-meetings-design.md` (two tracks, live draft), `2026-10-03-meeting-notes-design.md` (notes panel)
**Canvas (reference only):** https://claude.ai/artifact/PR9VNSQ5kVgTNYse96vCva, row C (light) and the dark row. This spec is the source of truth; the canvas files are not in the repo.

## 1. Purpose

The app works but looks like a default form: grey boxes, uppercase labels, glyphs in button text (`● Record`, `■ Stop`, `Export ▾`, `⋯`, `✎`), and a native audio bar that has nothing to do with the transcript. The user asked for a UI that is minimal and simple but attractive and modern, and picked direction C ("Ribbon") out of three on a design canvas:

> Every speaker has a colour, and the meeting is a timeline.

Speaker colour is the one bold element. It links the speaker lanes, the transcript, the action-item owners and the small strip on every meeting in the sidebar. Everything else stays quiet: white ground, one typeface, few borders, no shadows except on floating menus.

## 2. Scope

In scope:
- New visual system (tokens, light and dark, bundled typeface, icon set) applied to every pane.
- Meeting page: speaker lanes that replace the native audio bar (play/pause, seek, playhead), a highlight on the segment being played, notes and transcript side by side.
- Recording page: live activity lanes built from the existing level events, small signal bars instead of the meters.
- Sidebar: meetings grouped by day; each meeting shows a small speaker strip.
- One new Rust command that returns those strips.
- Pure TypeScript helpers with tests run by Node's built-in test runner.

Out of scope:
- New features beyond the canvas: auto-scroll of the transcript, keyboard shortcuts, search, playback speed.
- Changes to recording, transcription, notes generation or export behaviour.
- A settings screen or a theme switch. The app follows the macOS appearance, as today.

## 3. Decisions

| Topic | Decision |
|---|---|
| Direction | C "Ribbon" (user choice from three: Quiet, Deck, Ribbon) |
| Dark mode | Designed up front; follows `prefers-color-scheme` like today |
| Typeface | Plus Jakarta Sans, a variable font by Tokotype (Indonesia), bundled in the app because it must work offline |
| Sidebar strip | Needs per-meeting speaker data; a small Rust command computes it (user choice over dropping the strip) |
| Audio playback | A hidden `<audio>` element driven by our own play/pause button and the lanes; the native control bar goes |
| Tests | Logic lives in pure `.ts` modules tested with `node --test` (Node 26 strips types). No new npm dependency |

## 4. Visual system

### 4.1 Colour tokens

Defined once as CSS custom properties on `:root`, redefined under `@media (prefers-color-scheme: dark)`.

| Token | Light | Dark | Used for |
|---|---|---|---|
| `--bg` | `#FFFFFF` | `#121418` | main pane, dialog (light) |
| `--panel` | `#F4F5F7` | `#1A1D22` | sidebar, lane tracks, current segment, notes empty hint |
| `--well` | `#E7E9ED` | `#121418` | segmented control ground, disabled Record button, meeting hover |
| `--trough` | `#E7E9ED` | `#2A2F36` | sidebar strip track, progress track, unlit signal bars, unknown owner circle (dark `--well` equals `--bg`, so tracks need their own token) |
| `--raised` | `#FFFFFF` | `#22262C` | selected meeting, selected segment of a control, menus, dialog (dark), secondary buttons |
| `--line` | `#E1E4E9` | `#2E333A` | control borders, ring around the selected meeting |
| `--divider` | `#E7E9ED` | `#2A2F36` | rules between header, notes and transcript |
| `--ink` | `#15171C` | `#E8EAED` | headings, labels, names |
| `--text` | `#15171C` | `#D3D6DB` | transcript and notes body text |
| `--muted` | `#5C6370` | `#9AA1AC` | meta, times, captions (≥ 5.5:1 on `--bg` and `--panel`) |
| `--inverse` | `#15171C` | `#E8EAED` | primary buttons, play and stop buttons, transcribing bar |
| `--on-inverse` | `#FFFFFF` | `#121418` | text and icons on `--inverse` |
| `--playhead` | `#15171C` | `#FFFFFF` | playhead across the lanes |
| `--dialog` | `#FFFFFF` | `#22262C` | dialog ground |
| `--on-spk-0` … `--on-spk-7` | white; `#15171C` on 1, 5, 6 | `#121418` | initial inside an owner circle, per speaker colour (≥ 4.5:1) |
| `--float` | `0 8px 24px rgb(0 0 0 / 0.12)` | `… / 0.4` | shadow of menus and dialogs |
| `--record` | `#D1343C` | `#D1343C` | Record button fill (white text, 4.7:1) |
| `--record-mark` | `#D1343C` | `#F0565C` | recording dots, the live strip, the square in Stop |
| `--record-text` | `#B42A31` | `#F47A7F` | "Live", "Failed" and other red text |
| `--focus` | `#3657D6` | `#8FA6FF` | focus ring, links |

### 4.2 Speaker palette

Eight colours, assigned by the speaker's index in `MeetingDetail.speakers` (first appearance in the transcript) and cycled after eight. Neighbours differ in lightness as well as hue.

| Index | Light | Dark |
|---|---|---|
| 0 | `#3657D6` blue | `#7D95FF` |
| 1 | `#D9731A` orange | `#F2994A` |
| 2 | `#12857A` teal | `#34BFAE` |
| 3 | `#8B3FA8` plum | `#C084E0` |
| 4 | `#C93D7E` pink | `#F07AAE` |
| 5 | `#7A8A1E` olive | `#B5C547` |
| 6 | `#2B8FD1` sky | `#5CB8F0` |
| 7 | `#8A5A3C` brown | `#C9946C` |

They are exposed as `--spk-0` … `--spk-7` so light and dark switch in CSS; components only pick an index.

**Invariant.** The index used by the sidebar strip (Rust, §6) and the index of `MeetingDetail.speakers` (Rust `library::speakers()`) come from the same first-appearance order, so a speaker has the same colour in the sidebar and on the meeting page. A Rust test pins this.

In the recording lanes, "Saya" (mic) uses index 0 and "Others" (system) index 1.

### 4.3 Type

One family: Plus Jakarta Sans, weights 400 to 800 (variable `wght`), latin subset, from fontsource 5.3.0 (`plus-jakarta-sans-latin-wght-normal.woff2`, OFL-1.1). Files under `app/src/assets/fonts/` with the licence; `@font-face` in `styles.css`. The CSP needs no change, because `default-src 'self'` covers a font served from the bundle. Fallback: `system-ui, sans-serif`.

| Role | Size / weight | Notes |
|---|---|---|
| Meeting title | 32 / 800 | letter-spacing −0.03em, line-height 1.1 |
| Recording timer | 80 / 800 | −0.045em, tabular numerals |
| Section heading (Notes, Transcript, dialog title) | 18 / 800 | −0.015em |
| Notes summary | 16 / 400 | line-height 1.6 |
| Body (transcript, notes, buttons in main) | 15 / 400 | line-height 1.6 |
| Sidebar title, small buttons | 14 / 500 (700 selected) | |
| Labels, meta, speaker names | 13 / 400 to 700 | |
| Times, group headers, strip labels | 12 / 400 to 600 | tabular numerals for times |

No uppercase labels. No middle-dot meta strings. Meta items are separate spans with a 16px gap.

### 4.4 Shape, space, icons

- Spacing on a 4px grid; main pane padding 32px top, 40px sides.
- Radii: 12px for buttons in the main pane, the Record button, transcript rows and menus; 10px for sidebar items and small controls; 8px for selects and icon buttons; 999px for round play/stop and dots; 16px for dialogs.
- Shadows only on floating layers (menus, dialog): `0 8px 24px rgb(0 0 0 / 0.12)` light, `/ 0.4` dark.
- Icons: one `Icon` component with inline stroke SVGs (16×16, 1.6 stroke, `currentColor`): record, stop, play, pause, import, export, more, regenerate. No glyphs or emoji in text.
- Focus: 2px `--focus` outline, 2px offset, on every interactive element.
- Motion: only the existing indeterminate progress bar; disabled under `prefers-reduced-motion`.

### 4.5 Buttons

| Kind | Look |
|---|---|
| Record | `--record` fill, white 700 text, record icon, 46px tall, full sidebar width |
| Primary | `--inverse` fill, `--on-inverse` text, 12px radius |
| Secondary | `--raised` fill, 1px `--line` border |
| Danger | `--record` fill, white text (dialog confirm for Delete) |
| Icon | 30 to 38px square, `--raised` fill, 1px `--line` border, `aria-label` |
| Round | Play/Pause 40px, `--inverse` fill |

## 5. Screens

### 5.1 Layout and window

```
┌ sidebar 264px (--panel) ─┬ main (--bg), padding 32/40 ───────────────────────────────┐
│ [ ● Record             ] │ Rapat penjualan mingguan            [⇪ Export] [⋯]        │
│ [ In person | Online   ] │ 3 Oct, 14:05   42 min   Online   4 speakers               │
│      ⤓ Import file       │                                                           │
│ Today                    │ (⏸) 12:20 of 42:10                                        │
│ ┌──────────────────────┐ │ Saya 21%      ▬▬     ▬    ▬▬ │      ▬▬                    │
│ │ Rapat penjualan…     │ │ Rina 35%   ▬▬   ▬▬     ▬▬▬  │▬           ▬▬              │
│ │ 14:05 ▬▬▬▬▬▬▬ 42 min │ │ Budi 20%        ▬▬▬    ▬    │   ▬▬▬                      │
│ └──────────────────────┘ │ Pak H. 24% ▬  ▬    ▬▬     ▬ │       ▬                    │
│ Wawancara kandidat…      │            00:00   10:00   20:00   30:00   40:00          │
│ 10:15 ▬▬▬▬▬▬        64%  │ ───────────────────────────────────────────────────────── │
│ Yesterday                │ Notes  [Indonesian ▾][↻] │ Transcript                     │
│ …                        │ Summary paragraph…        │ 11:48 ● Pak Hendra            │
│                          │ Keputusan                 │       Sekarang soal…          │
│                          │ • …                       │ ┌12:14 ● Rina (playing)─────┐ │
│                          │ Action item               │ └───────────────────────────┘ │
│                          │ (R) Kirim ulang… Rina, Jumat                               │
└──────────────────────────┴───────────────────────────┴───────────────────────────────┘
```

- The root is a row: sidebar `flex: 0 0 264px`, main `flex: 1; min-width: 0`. The sidebar scrolls on its own; the main pane scrolls on its own (as today). The window never gets narrower than 800px, so the sidebar always stays beside the main pane.
- Notes and transcript sit in a two-column grid (`minmax(280px, 380px)` and the rest) with a vertical divider. The main pane is a size container; at 800px or less of pane width (about 720px of content) a container query stacks the transcript under the notes and turns the divider horizontal.
- At the 800px minimum window the main pane is ~536px wide. Everything stacks, and lanes keep their 132px label column.
- The default window grows from 1100×720 to 1280×800 so the side-by-side layout shows at first launch; the minimum stays 800×500 (accepted, see §10).

### 5.2 Sidebar

From top: Record button, mode control (In person / Online, segmented on `--well` with the selected half on `--raised`), Import file (quiet text button with icon), then the meeting list.

Meetings are grouped under 12/600 `--muted` headers: **Today**, **Yesterday**, **Previous 7 days**, then one group per month ("September 2026"), newest first. The grouping uses the meeting's `created_at` in local time.

Each meeting is one button, 10px radius, two lines:
1. Title, 14px, ellipsis; 700 when selected.
2. Left: time of day ("14:05") for Today and Yesterday, else the date ("2 Oct"); middle: the strip (4px tall, `--trough` track, flexible width); right: a status text.

The selected meeting gets `--raised` fill and a 1px `--line` ring. While recording, the Record button turns into a disabled "Recording" button on `--well` with a red dot.

| Status | Strip | Right text | Colour |
|---|---|---|---|
| `ready` | speaker runs from §6 (empty track until loaded) | duration ("42 min") | `--muted` |
| `transcribing` | `--inverse` bar at `done/total`; empty while indeterminate | "64%" or "…" | `--muted` |
| `queued` | empty | Queued | `--muted` |
| `recording` | full `--record-mark` | Live | `--record-text`, 700 |
| `failed` | empty | Failed | `--record-text` |
| `cancelled` | empty | Cancelled | `--muted` |
| `recovered` | empty | Recovered | `--muted` |

### 5.3 Meeting page (status `ready`)

**Header.** Title (32/800) with Export and More on the right. Meta row: date and time, duration, the original file name for imports, "Online" when the meeting has system audio, and "N speakers". Rename turns the title into an input of the same size.

**Export menu** (`<details>`): summary is a secondary button "Export" with the export icon; items Markdown, Word, JSON. **More menu**: icon button `aria-label="More actions"`; items Rename meeting, Transcribe again, Delete (`--record-text`). Menu panel: `--raised`, 1px `--line`, 12px radius, 6px padding, floating shadow; items 36px tall, 8px radius, `--panel` on hover.

**Player and lanes.** A row with the round Play/Pause button and "12:20 of 42:10" (current 700, rest `--muted`). Under it one lane per speaker:

- Label column, 132px: the speaker name (13/700) and share of speech time ("35%", `--muted`). The name is a button; clicking it turns it into an inline input that renames the speaker (replaces today's chips; Enter/blur saves, Escape restores).
- Track column: one element with `role="slider"` covering all lanes. Each lane is a 16px `--panel` track with that speaker's segments as rounded bars in the speaker colour. A 2px `--inverse` playhead crosses all lanes. Clicking anywhere in the column seeks there. Keyboard: Left/Right ±5 s, Home/End; `aria-valuemin/max/now` in seconds and `aria-valuetext` "12:20 of 42:10".
- Under the tracks, tick labels every 1, 5, 10, 30 or 60 minutes, the smallest step that gives at most six ticks.

Shares are each speaker's summed segment time over all segment time, rounded; they may not add up to exactly 100.

**Notes column.** Header: "Notes" (18/800), language select (`aria-label` "Notes language"), and:
- no notes yet: a primary "Generate notes" button, and under the header one `--muted` line "Summary, decisions and action items from this transcript.";
- notes present: an icon button "Regenerate notes" (same confirmation as today when edited);
- generating: the button is disabled. The first time, it reads "Generating notes…"; on regenerate, that line shows in place of the body, which is hidden (as today).

Body: the summary as a lead paragraph (16px) without a visible heading (its placeholder still names it); "Keputusan"/"Decisions", "Action item"/"Action items" and topics as 13/700 `--muted` headings over 15px content. Each action item starts with a 24px circle holding the owner's initial. The circle takes that speaker's colour when the owner matches a speaker name (case-insensitive), else `--trough` with a `--muted` initial. The task follows, then the owner and due as one 13px `--muted` line of two editable fields (placeholders "owner", "due"). Topic titles are 15/700 over their points. All fields stay editable in place with the current Enter/Escape/blur rules. Exports are unchanged.

**Transcript column.** "Transcript" (18/800), then one row per segment: a 48px time column and the content. Row padding 10/12, 12px radius. Content: a speaker line (8px dot in the speaker colour, then the speaker `<select>` styled as 13/700 text with "New speaker…" kept) and the editable text (15px, `--text`). The segment at the playhead (the last one whose start ≤ current time) gets `--panel` fill and a 700 `--ink` time. Clicking a time plays from there. Text editing rules are unchanged.

### 5.4 Recording page

```
● Meeting 3 Oct 15:20                         Other participants
00:18:42                                      [Auto ▾]   [■ Stop]

Saya    MacBook Pro Microphone   ▬▬  ▬ ▬▬▬   ▬   ▬▬     ▂▄▆█░
Others  System audio            ▬  ▬▬▬    ▬▬   ▬▬  ▬▬   ▂▄░░░
No system audio yet. If others are already talking, … Open System Settings
Let everyone in the meeting know it is being recorded.
─────────────────────────────────────────────────────────────
Live draft. The final transcript is made after you stop.
● Others  Jadi pengiriman ke Makassar mundur dua hari…
● Saya    Oke, nanti saya kabari tim gudang…
```

- Centered column, max 720px. Meeting title with a red dot (13, `--muted`); the timer (80/800, `formatClock`).
- Right of the timer: the speakers select (label above it: "Other participants" online, "Speakers" in person) and Stop (primary, 48px, with a `--record-mark` square).
- **Activity lanes.** Online: "Saya" (mic device) and "Others" (system device); in person: one lane "Mic" with the device. Label column 168px (name 14/700, device 12 `--muted`, ellipsis), a 22px track, and five signal bars (heights 6 to 18px) on the right.
  - Data: the existing `recording-level` event (every 100 ms per track). Samples are bucketed per whole second since the recording started; a second is active when its loudest sample has RMS ≥ `ACTIVE_RMS = 0.02`. Consecutive active seconds merge into one span.
  - The track always shows the whole recording so far: a span's left and width are its start and length over the elapsed seconds.
  - Signal bars: the lit count is `ceil(min(1, rms × 4) × 5)` of the latest sample (the scale the old meter used), in the lane colour; unlit bars `--trough`.
  - It works with `live` false, because it only needs level events.
- The "No system audio yet" hint and its Open System Settings link, and the recording notice, stay as today.
- Live draft (only when `live`): caption, then rows with an 8px dot (index 0 for mic, 1 for system) and 13/700 name ("Saya"/"Others"; no dot or name in person) above 15px text. The failure caption stays.

### 5.5 Other panes

All use the meeting header (title 32/800 and meta) where they show a meeting.

- **No meeting selected:** the text "Record a meeting or import an audio file to get started." as a 16px `--muted` lead paragraph at the top of the main pane.
- **Progress (`queued`/`transcribing`):** stage name (15/600) and clip count (`--muted`) on one row, a 6px `--trough` track with an `--inverse` fill (indeterminate animation kept), "You can keep using the app…" (`--muted`), and Cancel (secondary). Max width 520px.
- **Status (`failed`, `cancelled`, `recovered`):** heading 18/800, body (`--record-text` for failed, else `--muted`), then speakers select, Transcribe (primary) and Delete (secondary).
- **Recording elsewhere:** `--muted` line and Stop (primary with the red square).
- **Microphone / system audio blocked:** heading 18/800, body `--muted`, Open System Settings (primary), Continue with mic only (secondary, system case), Dismiss (secondary).
- **Setup (model download):** centered column, max 560px, 12vh from the top: title 32/800, body `--muted`, one row per model (label, `--muted` progress text, 6px track), Download/Retry (primary), hint 12px `--muted`.
- **Confirm dialog:** overlay `rgb(0 0 0 / 0.4)`; dialog `--bg` (dark: `--raised`), 16px radius, 24px padding, `min(440px, 90vw)`, floating shadow; title 18/800, body 15 `--muted`, actions right-aligned: Cancel (secondary), confirm (primary, or danger for Delete).
- **Toast:** bottom center, `--inverse` fill, `--on-inverse` 14px text, 12px radius, "Dismiss" underlined in the same colour.

### 5.6 Copy changes

| Where | Before | After |
|---|---|---|
| Record button | `● Record` | Record (with icon) |
| Stop button | `■ Stop` | Stop (with icon) |
| Export menu | `Export ▾` | Export (with icon) |
| More menu | `⋯` | icon, `aria-label` "More actions" |
| Speaker chips | `Name ✎` | gone; names live in the lanes |
| Sidebar pill for recording | REC | Live |
| Draft caption | Draft — the final transcript is made after Stop. | Live draft. The final transcript is made after you stop. |
| Meta strings | joined with ` · ` | separate spans |
| Notes, no notes yet | (nothing) | Summary, decisions and action items from this transcript. |

## 6. Backend: speaker strips

`library.rs`:

```rust
/// Who talks most in each of `buckets` equal slices of the meeting, as an index into
/// `speakers(meta, t)`; `None` where nobody talks.
pub fn speaker_strip(t: &Transcript, buckets: usize) -> Vec<Option<u8>>
```

- Duration: `t.audio.duration_s`, or the last segment's end when that is 0.
- A bucket takes the speaker with the largest overlap with it; ties go to the earlier index.
- Speaker index: first appearance in `t.segments`, the same order as `speakers()`. Capped at `u8::MAX`.

`commands.rs`:

```rust
const STRIP_BUCKETS: usize = 48;

#[tauri::command(async)]
pub fn meeting_strips(state: State<'_, AppState>) -> Res<HashMap<String, Vec<Option<u8>>>>
```

- For every listed meeting with status `ready` and a readable transcript. A transcript that fails to load is logged to stderr and skipped, like `readable_notes`.
- `async` so reading many transcripts runs off the main thread (plain file I/O; no blocking HTTP, so no `spawn_blocking` needed).
- Registered in `lib.rs`; `api.meetingStrips()` in `api.ts`.

The frontend loads the strips at start, again when a `meeting-updated` event reports `ready`, and after a segment is moved to another speaker. Runs of equal buckets are merged into spans before rendering.

## 7. Frontend structure

New pure modules (no React, no Tauri imports) with `*.test.ts` next to them:

| Module | Functions |
|---|---|
| `src/lib/timeline.ts` | `lanes(segments, speakers, duration)` returns, per speaker, the share and spans in % · `ticks(duration)` · `currentIndex(segments, t)` · `stripRuns(strip)` · `ownerIndex(owner, speakers)` |
| `src/lib/groups.ts` | `groupMeetings(metas, now)` returns `{ label, items }[]` · `timeLabel(meta, now)` |
| `src/lib/activity.ts` | `addSample(buckets, elapsedS, rms)` · `activitySpans(buckets, elapsedS)` · `litBars(rms)` |

Components:
- `Icon.tsx` (new): `<Icon name="…" />`.
- `SpeakerLanes.tsx` (new, presentational): player row, lanes, slider, ticks, rename. Props: `speakers`, `segments`, `duration`, `current`, `playing`, `onToggle`, `onSeek(t)`, `onRename(label, name)`. `TranscriptPane` keeps owning the hidden `<audio>` (as it owns the native one today) and the `current`/`playing` state from its `timeupdate`, `play`, `pause` and `ended` events, so the lanes and the highlighted segment read the same value.
- Restyled: `Sidebar`, `TranscriptPane`, `NotesPanel`, `RecordingPane`, `ProgressPane`, `StatusPane`, `PaneHeader`, `SetupScreen`, `Confirm`, `Toast`, `SpeakersSelect`.
- `styles.css` is rewritten around the tokens; class names stay where components keep them.

`package.json` gains `"test": "node --test src/"`. `tsconfig.json` excludes `src/**/*.test.ts` (no `@types/node`; Node type-strips the tests and the pure modules have no Node imports).

## 8. Behaviour kept, restyled

Recording modes and permission panes; import; transcription progress and cancel; speakers count before transcribing and on Transcribe again; title rename; speaker rename; moving a segment to another or a new speaker; editing segment text (Enter saves, Shift+Enter newline is blocked as today, Escape restores); play from a timestamp; Export (Markdown, Word, JSON); Delete with confirmation; notes generate/regenerate/edit with the existing confirmation; toasts; the system-audio hint.

## 9. Testing

- `npm test` (Node) covers the three pure modules: lanes and shares, ticks, current segment, strip runs, owner matching, day groups and time labels (local dates built with `new Date(y, m, d, h)`), activity buckets and spans, signal bars.
- `cargo test`: `speaker_strip` (empty transcript, overlap and ties, duration fallback, index order equals `speakers()`), and `meeting_strips` over a temp library (ready only, unreadable transcript skipped).
- `npm run typecheck`, `cargo clippy` with no warnings.
- Manual check in the built app (`tauri build --debug`), light and dark (switch the macOS appearance):
  1. The font renders in the built bundle (not only in `vite dev`), offline.
  2. Sidebar groups, strips, the transcribing percentage and Live during a recording.
  3. Meeting page: play/pause, click-to-seek, keyboard on the lanes, playhead and highlighted segment move together; tick labels.
  4. Rename a speaker from its lane; move a segment to another and to a new speaker (strip and lanes update).
  5. Notes: generate from empty, edit, regenerate with confirmation, export still includes notes.
  6. Recording in person and online: lanes fill while people talk, signal bars move, Stop works, the hint shows when system audio stays silent.
  7. Window at 800px wide: notes stack above the transcript, nothing overflows sideways.
  8. Each rebuild resets the macOS system-audio permission: remove and re-allow it before the online check.

## 10. Trade-offs and open points

- **Native audio controls go.** The custom player has play/pause and seek only. Volume, mute and any playback-speed or AirPlay menu the WebKit control offers are dropped; the system volume still works. The user accepted this.
- **Default window 1280×800** (from 1100×720) so notes and transcript show side by side at first launch. The user accepted this.
- **Eight speaker colours**, then they repeat. Meetings with more than eight speakers are rare in this app's use.
- **Activity threshold** `ACTIVE_RMS = 0.02` is a first guess; the manual recording check may tune it.

### Differences from the canvas

- The canvas faded older live-draft lines; the app keeps them at full contrast (fading cost contrast for little gain).
- The canvas showed four speakers with fixed sample data; the app handles any count and cycles eight colours.
- The canvas showed no empty-notes, progress, status, setup, dialog or toast states; §5.5 defines them in the same system.

## 11. As built

Built on branch `feat/ui-redesign` (plan tasks 1 to 8, each with a spec and a code-quality review, then a whole-branch review). Automated checks at the end: 73 app + 89 core + 1 CLI Rust tests, clippy clean, 19 Node tests, `tsc` clean, Vite build with the bundled font.

**Manual check (2026-10-04, debug build of `383d041`).** The user went through §9 steps 1 to 8 in light and dark mode and reported everything fine: font offline, sidebar groups and strips, lanes with play/seek/keyboard and the highlighted segment, speaker rename and segment moves updating lanes and strips, notes generate/edit/regenerate/export, recording in person and online, and stacking at the minimum window width. `ACTIVE_RMS` stays 0.02.

**Differences from the plan, found in review:**
- Token `--trough` was added (§4.1). In dark mode `--well` equals `--bg`, so the progress track, strips, signal bars and unknown-owner circle were invisible.
- Progress bars carry `role="progressbar"` with values; the confirm dialog is labelled by its heading.
- Lane spans are clipped to the track; strip run widths come from whole bucket counts; time of day has one formatter (`formatTime`).
- Strip answers that arrive out of order are ignored; a deleted meeting's strip is dropped; strips refresh only after a successful segment move.
- Transcript rows are memoised components and lanes are memoised, so playback (about 4 updates a second) doesn't re-render every row; on the recording page the activity lanes and the draft list are memoised and `addSample` keeps the array when nothing changed (about 20 level events a second).
- The sidebar strip has no 1px gaps between runs (the gaps pushed the end of long meetings out of view).
- No segment is highlighted until playback has started.
- The Stop square uses `--record` on primary buttons (contrast on the light dark-mode button).
- `STRIP_BUCKETS` is private.
- Node's ICU abbreviates September as "Sept" (`formatDate`, unchanged); tests avoid September dates.

**Follow-up fixes (2026-10-04):** menus also close on Escape and on a click outside; an audio `play()` failure other than an abort shows a toast; owner initials use a text colour per speaker colour (`speakerInk`, dark on orange, olive and sky).
