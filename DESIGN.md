---
name: Meeting Annotator
description: Warm Paper pairs an adaptive library sidebar and command finder with personal notes, a linked transcript, contextual Ask, and a paper meeting document.
colors:
  obsidian-ink: "#292923"
  obsidian-deep: "#171716"
  obsidian-accent-soft: "#ebe9e2"
  paper-canvas: "#fffdf8"
  paper-recess: "#f5f1e8"
  stone-hairline: "#e6e1d6"
  stone-rule-strong: "#cecac0"
  warm-pewter: "#6d695f"
  brand-amber: "#edaa41"
  gallery-ochre: "#b57420"
  ochre-wash: "#f9eacb"
  ochre-umber: "#985609"
  ochre-rule: "#e4c48e"
  terracotta-record: "#b83a32"
  terracotta-deep: "#a3312a"
  terracotta-text: "#a63029"
  terracotta-wash: "#fbeceb"
  mineral-sage: "#2f6f55"
  sage-wash: "#e9f3ee"
  speaker-cobalt: "#3d5e82"
  speaker-sienna: "#b36034"
  speaker-verdigris: "#2d7568"
  speaker-plum: "#7a5487"
  speaker-rosewood: "#a35067"
  speaker-olive: "#6e7632"
  speaker-cerulean: "#3b768f"
  speaker-chestnut: "#886146"
typography:
  timer:
    fontFamily: "JetBrains Mono, ui-monospace, monospace"
    fontSize: "21px"
    fontWeight: 550
    lineHeight: 1.05
    letterSpacing: "-0.035em"
    fontFeature: '"tnum"'
  headline:
    fontFamily: 'Georgia, "Times New Roman", serif'
    fontSize: "clamp(28px, 4cqw, 38px)"
    fontWeight: 400
    lineHeight: 1.15
    letterSpacing: "-0.025em"
  title:
    fontFamily: "Hanken Grotesk, system-ui, sans-serif"
    fontSize: "18px"
    fontWeight: 650
    lineHeight: 1.5
    letterSpacing: "-0.025em"
  body:
    fontFamily: "Hanken Grotesk, system-ui, sans-serif"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.5
    letterSpacing: "0em"
  label:
    fontFamily: "Hanken Grotesk, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 600
    lineHeight: 1.5
    letterSpacing: "0em"
  caption:
    fontFamily: "Hanken Grotesk, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 550
    lineHeight: 1.3
    letterSpacing: "0em"
  mono:
    fontFamily: "JetBrains Mono, ui-monospace, monospace"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: 1.3
    letterSpacing: "0em"
    fontFeature: '"tnum"'
rounded:
  xs: "4px"
  sm: "5px"
  md: "6px"
  btn: "7px"
  card: "9px"
  dialog: "10px"
  pill: "999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "14px"
  lg: "18px"
  xl: "26px"
  rail: "244px"
components:
  button-primary:
    backgroundColor: "{colors.obsidian-ink}"
    textColor: "{colors.paper-canvas}"
    typography: "{typography.label}"
    rounded: "{rounded.btn}"
    padding: "0 12px"
    height: "36px"
  button-secondary:
    backgroundColor: "{colors.paper-canvas}"
    textColor: "{colors.obsidian-ink}"
    typography: "{typography.label}"
    rounded: "{rounded.btn}"
    padding: "0 12px"
    height: "36px"
  button-secondary-hover:
    backgroundColor: "{colors.paper-recess}"
    textColor: "{colors.obsidian-ink}"
  button-record-sidebar:
    backgroundColor: "{colors.obsidian-ink}"
    textColor: "{colors.paper-canvas}"
    typography: "{typography.body}"
    rounded: "{rounded.btn}"
    padding: "0 14px"
    height: "42px"
  button-danger:
    backgroundColor: "{colors.terracotta-record}"
    textColor: "#ffffff"
    typography: "{typography.label}"
    rounded: "{rounded.btn}"
    padding: "0 12px"
    height: "36px"
  button-danger-hover:
    backgroundColor: "{colors.terracotta-deep}"
  button-mark:
    backgroundColor: "{colors.ochre-wash}"
    textColor: "{colors.ochre-umber}"
    typography: "{typography.label}"
    rounded: "{rounded.btn}"
    padding: "0 12px"
    height: "36px"
  button-icon:
    backgroundColor: "{colors.paper-canvas}"
    textColor: "{colors.warm-pewter}"
    rounded: "{rounded.btn}"
    width: "36px"
    height: "36px"
  segmented-control:
    backgroundColor: "{colors.paper-recess}"
    rounded: "{rounded.btn}"
    padding: "2px"
  segmented-item-active:
    backgroundColor: "{colors.paper-canvas}"
    textColor: "{colors.obsidian-deep}"
    typography: "{typography.caption}"
    rounded: "{rounded.sm}"
    padding: "0 7px"
    height: "28px"
  input-field:
    backgroundColor: "{colors.paper-canvas}"
    textColor: "{colors.obsidian-ink}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    padding: "6px 9px"
  finder-field:
    backgroundColor: "{colors.paper-canvas}"
    textColor: "{colors.obsidian-ink}"
    typography: "{typography.body}"
    rounded: "{rounded.card}"
    padding: "4px 8px 4px 12px"
  annotation-badge:
    backgroundColor: "{colors.ochre-wash}"
    textColor: "{colors.ochre-umber}"
    typography: "{typography.caption}"
    rounded: "{rounded.xs}"
    padding: "1px 5px"
  speaker-lane-track:
    backgroundColor: "{colors.paper-canvas}"
    rounded: "{rounded.xs}"
    height: "24px"
  workspace-plate:
    backgroundColor: "{colors.paper-canvas}"
    rounded: "{rounded.card}"
    padding: "16px 17px"
  toast-pill:
    backgroundColor: "{colors.paper-recess}"
    textColor: "{colors.obsidian-ink}"
    typography: "{typography.body}"
    rounded: "{rounded.pill}"
    padding: "6px 7px 6px 12px"
---

# Design system: Meeting Annotator

## Warm paper

During a meeting, give the owner room to write directly on the paper page. Keep the timer, capture status, audio activity, and recording controls visible in a compact console above the scratchpad. Open the live transcript on request.

After transcription, open on **Overview** with the summary, decisions, action items, and topics. Keep personal notes in **My notes** and the linked conversation in **Transcript**. Clicking a citation moves the reader to the source segment and, when audio is available, seeks to its timestamp. Keep provider disclosures, consent prompts, transcription failures, and retention notices visible at the point of action.

Use a warm paper background, dark ink text, and ochre marks. Separate regions with whitespace and `1px` hairlines. Reserve drop shadows for overlays.

## Colors

Warm stone neutrals, an adaptive theme-aware sidebar, and muted mineral speaker pigments keep long review sessions legible in light and dark modes.

### Primary
- **Obsidian Ink** (`#292923`, `--ink`, `--text`, `--accent`; dark `#f8f3e8`). Primary text, primary buttons (`.btn-primary`, `.play-btn`, enabled sidebar `.record-btn`), active playhead line, and waveform bars.
- **Obsidian Deep** (`#171716`, `--accent-ink`; dark `#f3f1ec`). High-contrast ink on pressed filter buttons, active segmented tabs, and links.
- **Obsidian Accent Soft** (`#ebe9e2`, `--accent-soft`; dark `#2b2a26`). Selection fill for active transcript segments, active speaker-lane rows, open menus, and pressed filter toggles.
- **Paper Canvas** (`#fffdf8`, `--surface`, `--bg`, `--on-accent`; dark `#242420`). Main workspace background, resting button fill, input fill, and text color inside obsidian primary buttons.

### Secondary
- **Brand Amber** (`#edaa41`, `--amber`). Brand bookmark accent in the sidebar and top bar, active meeting left accent bar (`box-shadow: inset 3px 0 var(--amber)`), and the record dot inside the sidebar **New meeting** button.
- **Gallery Ochre** (`#b57420`, `--mark`; dark `#dda34c`). Focus outlines (`--focus`), text caret, doubled bookmark ticks on the speaker timeline, progress bar fill, and active stepper dots.
- **Ochre Wash** (`#f9eacb`, `--mark-soft`; dark `#493820`). Background tint for annotation badges, citation pills, margin-note previews, live-marker banners, `.btn-mark`, search highlights, active sidebar filters, and outdated-notes alerts.
- **Ochre Umber** (`#985609`, `--mark-ink`; dark `#ffc679`). High-contrast text and icon ink over Ochre Wash fills, sidebar mark counts, live marker rows, and text selections (`::selection`).
- **Ochre Rule** (`#e4c48e`, `--mark-line`; dark `#664b20`). Hairline border framing ochre annotation badges, active tag pickers, margin notes, and `.btn-mark`.

### Tertiary
- **Terracotta Record** (`#b83a32`, `--record`; dark `#c4423a`). Live capture tally dot, `.btn-danger` (such as **Stop** and destructive confirmations), and pulsing `.rec-dot` ring. Hover shifts to **Terracotta Deep** (`#a3312a`, `--record-hover`; dark `#d44f47`), with **Terracotta Wash** (`#fbeceb`, `--record-soft`; dark `#331d1b`) and `--record-text` (`#a63029`; dark `#eb8a84`) for error copy and destructive menu items.
- **Mineral Sage** (`#2f6f55`, `--success`; dark `#58ae89`) with **Sage Wash** (`#e9f3ee`, `--success-soft`; dark `#192b23`). Completed transcription stage indicators, solid completed stepper connectors, and decision checkmarks in **Overview**.
- **Speaker pigments** (`--spk-0` through `--spk-7`). Eight mineral hues cycled modulo 8 for speaker timeline spans, sidebar strips, speaker dots, and action-item avatars: Cobalt (`#3d5e82`, dark `#7fa4cc`), Sienna (`#b36034`, dark `#dc9468`), Verdigris (`#2d7568`, dark `#68b8a7`), Plum (`#7a5487`, dark `#bc96c9`), Rosewood (`#a35067`, dark `#d98ca3`), Olive (`#6e7632`, dark `#b2ba6a`), Cerulean (`#3b768f`, dark `#74b1cc`), and Chestnut (`#886146`, dark `#c9a082`). Light mode pairs white avatar ink (`#ffffff`); dark mode uses pigment-matched dark inks (`--on-spk-0` through `--on-spk-7`).

### Neutral
- **Paper Recess** (`#f5f1e8`, `--surface-subtle`, `--rail-bg`; dark `#1c1c19`). Sidebar background, recessed segmented wells, collapsed Ask opener bar, docked Ask textarea, row hover fills, and status toast background.
- **Stone Hairline** (`#e6e1d6`, `--line`, `--rail-line`; dark `#403e37`) and **Stone Rule Strong** (`#cecac0`, `--line-strong`; dark `#42403b`). Region dividers and resting borders (`--line`), stepping up to `--line-strong` for form inputs, hover borders, `<kbd>` caps, and scrollbars.
- **Warm Pewter** (`#6d695f`, `--muted`, `--rail-muted`; dark `#b6b1a5`). Secondary metadata, quiet buttons, placeholder text, and section hints.
- **Adaptive sidebar tokens.** All `--rail-*` tokens map to the active light or dark theme (`--rail-bg: var(--surface-subtle)`, `--rail-surface: var(--surface)`, `--rail-ink: var(--ink)`, `--rail-muted: var(--muted)`, `--rail-focus: var(--mark-ink)`, `--rail-mark: var(--mark-ink)`, `--rail-mark-bg: var(--mark-soft)`). The sidebar uses a darker warm paper in light mode and a recessed charcoal in dark mode rather than a fixed dark rail.

**The ochre means marked rule.** Gallery ochre (`#b57420` light, `#dda34c` dark) and its wash and umber tokens are reserved for human annotations, keyboard focus rings, text selection, active sidebar filters, and active processing state. Do not use ochre for generic primary buttons or decorative fills.

## Typography

Use Georgia serif for workspace headlines, Hanken Grotesk for UI controls and prose, and JetBrains Mono for timecodes and counts.

### Hierarchy
- **Headline.** Regular Georgia serif (`clamp(28px, 4cqw, 38px)`, weight 400, line-height `1.15`, `-0.025em` tracking) on `.pane h1` and `.ask-full h1`. Recording headers drop to `22px` below `520px` container width, and short review viewports (`max-height: 650px`) scale the headline to `24px`.
- **Timer.** `JetBrains Mono` at `21px` (`550` weight, `1.05` line-height, `-0.035em` tracking, `tabular-nums`) for `.recording-state .timer` and `.hud-clock`.
- **Title.** `Hanken Grotesk` at `18px` (`650` weight, `1.5` line-height, `-0.025em` tracking) for `.section-title` headings.
- **Document prose.** `Hanken Grotesk` at `15px` (`1.65` line-height) for `.notes-block` content, `16px` (`1.7` line-height) for `.notes-lead` summaries, `17px` for `.notes-block h3`, and `16px` (`1.65` line-height) for the borderless `.live-scratchpad textarea`.
- **Body.** `Hanken Grotesk` at `14px` (`400` weight, `1.5` base or `1.55` transcript line-height, `70ch` to `72ch` max measure) for transcript segments (`.segment-text`), dialogs, and base UI text.
- **Label.** `Hanken Grotesk` at `13px` (`600` weight, `1.5` line-height) for buttons (`.btn`), speaker lane labels, sidebar meeting titles (`550` weight, `650` when selected), topic headings, and search inputs.
- **Caption.** `Hanken Grotesk` at `12px` (`550` weight, `1.3` line-height) for compact buttons, filter chips, annotation badges, sidebar date groups, finder metadata, margin notes, and hints.
- **Mono.** `JetBrains Mono` (`400` to `600` weight, `12px`, or `13px` in `.transport-time`, `1.3` line-height, `tabular-nums`) for timestamps, timeline ruler ticks, talk-share percentages, counts, progress ratios, and `<kbd>` hints.

### Named rules
**The tabular evidence rule.** Apply `.mono` (`JetBrains Mono` with `tabular-nums`) to every timecode, duration, share percentage, count badge, and keyboard hint so live clocks and playback counters stay aligned. Keep prose, speaker names, and button copy in `Hanken Grotesk`.

## Layout

The app shell pairs a collapsible left sidebar (`.sidebar`, `clamp(225px, 24vw, 244px)`) with a `.desk` column containing the `.desk-bar` top bar, the active `.pane`, and the contextual `.ask-dock`.

### Adaptive sidebar and top bar
The `.desk-bar` holds **Toggle library**, the `BrandMark` when the sidebar is closed, and a **Library** button that returns to the home **Meetings** finder. Right-aligned controls change by context:
- On the home **Meetings** finder with the sidebar closed, the bar shows **Import file…**, the **Recording mode** selector (**Online** or **In person**), and **New meeting**.
- In a ready meeting, the bar shows the **Overview**, **Transcript**, and **My notes** segmented switcher (`.workspace-switch`).
- While a recording runs in the background, the bar shows **Return to recording**.

The sidebar automatically closes on viewports `760px` and narrower, on the empty or home library view, during recording, when **Transcript** is open, or when the docked Ask panel is expanded. At `760px` and below, opening the sidebar renders a `min(292px, 92vw)` slide-over drawer over a `.drawer-shade` backdrop, and adds a **Library** row at the top of the workspace list.

### Home finder and command palette
When meetings exist and none is selected, the workspace opens `.home-finder` (`max-width: 820px`) with the **Meetings** headline, an **Action items** button showing the open count, a `.finder-field` search bar with a **Commands** (`⌘K` or `Ctrl K`) trigger, and date-grouped `.finder-row` entries.

Pressing `Cmd+K` or `Ctrl+K`, or selecting **Commands**, opens `#commands` (`.dialog.dialog-wide.commands`, max-height `min(76dvh, 620px)`). It searches commands (**Record online**, **Record in person**, **Import file…**, **Action items**, light or dark mode toggle, **Settings**), meeting titles, and deep content matches (**In transcripts, notes & marks**).

### Meeting review
Ready meetings open in **Overview** inside a centered paper column (`max-width: 810px`).
- **Overview** renders the editable summary, decisions, action items, and topics without card borders. Generation controls stay tucked behind **Regenerate notes** once notes exist.
- **Transcript** expands `.review-workspace` to `max-width: 1440px`. Above `880px` container width, **Overview** and **Transcript** sit side by side (`minmax(0, 1.2fr) minmax(325px, 1fr)`) separated by a left hairline; at `880px` and below, **Transcript** takes the full width. Opening a citation, searching the transcript, selecting a speaker, starting playback, or jumping to a mark switches to **Transcript**.
- **My notes** shows the meeting **Scratchpad** (`min-height: min(32dvh, 320px)`) in the main document column and hides the transcript column.
- **Timeline and player** sits at the bottom of the review workspace (`order: 2`) separated by a top hairline. It starts compact with **Timeline**, **Live markers** when marks exist, play and pause controls, elapsed time, and a range scrub slider. Expanding **Timeline** reveals skip controls, playback speed, **Auto-follow**, annotation navigation, **Talk time**, speaker lanes, and **Name suggestions**.

### Recording workspace
The recording view (`.recording-inner`, `max-width: 820px`) keeps the title and optional **Live transcript** toggle at the top, tags below, a compact hairline-bounded `.recording-console`, and a borderless **Live scratchpad** below. Enabling **Live transcript** widens the layout to `1270px` and opens the dashed `.draft` column on the right (stacking above the scratchpad at `700px` and below).

### Contextual Ask dock
On the home finder and ready meetings, `.ask-dock` starts collapsed as a bottom `.ask-opener` bar (**Ask this meeting…** or **Ask across meetings…**). Expanding it turns `.desk[data-asking]` into a two-column grid with `.ask-dock` on the right (`clamp(315px, 32vw, 440px)`) separated by a left hairline, and closes the left sidebar. At `680px` and below, the expanded dock covers the workspace pane. Full-page **Ask meetings** remains reachable from the sidebar.

## Elevation and depth

Resting review and recording workspaces sit directly on the `#fffdf8` (`#242420` dark) paper canvas with zero card shadows and no outer card borders. Hierarchy comes from spacing, typography, and `1px solid var(--line)` dividers.

Framed `1px solid var(--line)` plates (`9px` radius, zero shadow) are used only for discrete utility views and cards: `.progress`, `.status`, `.setup`, `.inbox-list`, `.inbox-empty`, `.hud-recording`, and full-page `.ask-turn` items.

**Shadow vocabulary.**
- **Floating overlay (`--float`).** `0 12px 34px rgb(23 23 22 / 0.14)` in light mode and `0 12px 34px rgb(0 0 0 / 0.48)` in dark mode. Applied only to dropdown menus (`.menu-items`, `.finder-actions > div`), timeline scrub previews (`.scrub-preview`), citation text previews (`.note-citation::after`), modal dialogs (`.dialog`, including `#commands`), the fixed retention notice (`.retention-review`), the status toast (`.toast`), and the narrow-screen `.sidebar` drawer (`max-width: 760px`).
- **Modal backdrop.** `rgb(20 19 17 / 0.54)` on `.dialog::backdrop` for consent, settings, command palette, and destructive confirmations, plus `rgb(20 18 12 / 18%)` on `.drawer-shade`.

### Named rules
**The grounded paper rule.** Review documents (`.notes`, `.transcript`, `.player`), recording consoles (`.recording-console`, `.live-scratchpad`), and utility plates (`.progress`, `.status`, `.inbox-list`) have no `box-shadow`. Reserve `--float` strictly for layers positioned above the layout flow.

## Shapes

Corner radii follow a tight geometric progression:
- **Micro marks (`2px` to `4px`).** Speaker timeline spans and sidebar strips (`2px`); `<kbd>` caps, lane tracks, annotation badges, note counts, status chips, timeline mark buttons, and menu items (`4px`).
- **Compact controls (`5px` to `6px`).** Segmented items, filter chips, small icon buttons, margin-note previews, and stage stepper indicators (`5px`); text inputs, selects, import buttons, live pills, scrub previews, and highlighted segments (`6px`).
- **Interactive actions (`7px` to `8px`).** Standard buttons, play and record triggers, search fields, sidebar meeting rows, and live-marker banners (`7px`); empty-state emblem, dropdown menus, and retention banner (`8px`).
- **Containers and dialogs (`9px` to `10px`).** Finder field, Ask opener, and utility plates (`9px`); modal dialogs (`10px`). Full pill radius (`999px`) is used for `.toast`, meeting tag chips (`.series-chip`), saved focus pills (`.notes-focus-pill`), and Mini HUD quick-tag buttons. `50%` circles are reserved for `7px` to `8px` speaker or tally dots and `19px` assignee avatars.
- **Border language.** Solid `1px` rules mark stable divisions and completed stages; `1px dashed` rules mark provisional or queued state (`.draft` live transcript, `.notes-outdated`, pending or recovered status chips, `.timeline-marks` baseline, `.add-tag`, and pending stepper connectors). Bookmarked timeline pins use a doubled `2px` vertical ochre tick (`border-inline: 2px solid var(--mark)`), while live markers render a framed flag icon.

## Components

Every interactive control keeps unambiguous keyboard focus (`2px solid var(--focus)`, `2px` offset) and `120ms` color and border transitions (`0s` under `prefers-reduced-motion`).

### Buttons
Rectangular controls (`36px` default height, `7px` radius, `0 12px` padding, `13px` semibold `Hanken Grotesk`, `6px` icon gap). In review workspaces, compact controls and icon targets enforce at least `32px` height (and `28px` minimum globally).
- **Primary (`.btn-primary`, `.play-btn`).** Obsidian fill (`--accent`) with paper ink (`--on-accent`). Hover mixes `84%` accent toward `--bg`. The play button is a `34px` by `34px` square.
- **Sidebar New meeting (`.sidebar .record-btn`).** `42px` tall obsidian button (`--ink` background, `--surface` text, `--amber` record icon) that shifts to `--mark-ink` on hover. When a recording is active, it disables to `--rail-surface` with `--rail-muted` ink and a pulsing tally dot.
- **Secondary (`.btn-secondary`, `.icon-btn`).** Paper fill (`--surface`), `1px solid var(--line)`, and `--text` ink. Hover shifts to `--surface-subtle` with `--line-strong` border and `--ink` text. Square icon buttons are `36px` by `36px` (`30px` by `30px`, `5px` radius for `.icon-btn.small`).
- **Destructive (`.btn-danger`).** Terracotta fill (`--record`) with white ink (`#ffffff`). Hover shifts to `--record-hover`. Used for **Stop** and destructive dialog confirmations.
- **Annotation mark (`.btn-mark`).** Ochre Wash fill (`--mark-soft`), `--mark-line` border, `--mark-ink` text; hover shifts the border to `--mark`.
- **Quiet and compact (`.btn-quiet`, `.btn.compact`).** Borderless transparent triggers (`0 7px` padding, `--muted` ink) for skip actions (`−5s`, `+5s`), **Copy**, **Insert into notes**, and **Regenerate notes**. Compact buttons use `30px` height (`32px` in review), `0 8px` padding, and `12px` type. Disabled controls drop to `0.55` opacity.

### Segmented controls and filter chips
- **Segmented switch (`.segmented`).** Recessed `--surface-subtle` well (`1px solid var(--line)`, `7px` radius, `2px` padding) with equal-width `28px` buttons (`5px` radius, `12px` medium). Selected items (`aria-pressed="true"`) lift onto `--surface` with `--line` border and `--accent-ink`. Inside `.sidebar`, pressed mode toggles and filters use `--mark-soft` with `--mark-ink`. Used for **Overview**, **Transcript**, and **My notes**; **In person** and **Online**; playback speed (`1×`, `1.25×`, `1.5×`, `2×`); carry-over scope; and inbox status filters.
- **Filter and tag chips (`.filter-btn`, `.tag-option`, `.annotation-action`).** `28px` height (`32px` in review), `5px` radius, `1px solid var(--line)`. Pressed transcript filters use `--accent-soft` and `--accent-ink`; pressed bookmark or tag chips use `--mark-soft`, `--mark-line`, and `--mark-ink`.

### Inputs, search, and inline editors
- **Form fields (`input`, `textarea`, `select`).** `--surface` fill, `1px solid var(--line-strong)`, `6px` radius, `6px 9px` padding (`36px` min-height in `.stacked-label`). Native `<select>` uses `appearance: none` with an inline SVG chevron at `right 8px center` and `26px` right padding.
- **Search fields (`.finder-field`, `.search-field`, `.transcript-search`).** Flex shells combining a leading search icon, borderless input, optional `<kbd>` shortcut hint, mono match counter, clear button, and previous and next buttons. `.finder-field` uses `9px` radius and a `2px solid var(--focus)` outline on `:focus-within`; `.search-field` and `.transcript-search` use `7px` radius and shift their border to `--focus`.
- **Inline editors (`.editable`, `.segment-text`).** ContentEditable prose blocks capped at `70ch` to `72ch` with a subtle `--bg` hover highlight and `2px solid var(--focus)` focus outline, committing on Enter or blur and reverting on Escape.

### Library sidebar and finder
- **Sidebar (`.sidebar`).** Shows the themed `BrandMark`, **Meeting Annotator** title, and **Close library** button; **New meeting**, **In person** and **Online** switch, and **Import file…**; workspace links (**Action items** with open count, **Ask meetings**, plus **Library** on narrow screens); **Meetings** count, **Search meetings**, collapsible **Filters** (`All`, `Annotated`, `Active`, and `#tag` chips), and date-grouped rows; footer with **Settings** and light and dark toggle. Selected meeting rows carry an inset `3px` left `--amber` bar; speaker strips reveal on selection, hover, or focus.
- **Home finder and `#commands` palette (`.finder`).** Uses `.finder-row` entries showing title, duration, open task count, speaker summary, status text, timestamp, inline **Retry** for failed jobs, and an options menu (**Open meeting**, **Ask this meeting**, **View action items**). In palette mode (`Cmd+K` or `Ctrl+K`), matching **Commands** render above meeting results and **In transcripts, notes & marks** hits.

### Meeting review and Share
- **Header and menus.** Displays the serif meeting title (or inline rename input), metadata row (date, duration, source, speaker count), **Share** dropdown (**Copy notes**, **Copy transcript**, **Interactive HTML**, **Markdown**, **Word**, **JSON**, **Action items (.ics)**), and **More actions** dropdown (**Rename meeting**, **Meeting tags (N)**, **Transcribe again**, **Delete audio**, **Delete**).
- **Overview (`.notes`).** Shows **Create an overview** (with **Write in My notes** link and generation controls) when empty, or the continuous notes document with **Regenerate notes** disclosure when populated. Hovering or focusing a `.note-citation` button previews the cited transcript text in a floating `--float` popover.
- **Speaker timeline (`.player`, `.lanes`).** Bottom-anchored bar that expands to proportional `24px` speaker lanes, `.timeline-marks` live flags and doubled-tick ochre bookmarks, translucent vertical guides, `.scrub-preview` hover and focus tooltip, **Talk time** breakdown table, and on-device **Name suggestions**.
- **Transcript segment row (`.segment`).** Two-column grid (`58px` mono timestamp trigger with start and end range preview and flexible body, `10px 5px 8px` padding, `1px solid var(--line)` bottom divider). Houses speaker dot, inline speaker reassignment `<select>`, clickable `.annotation-badge`, editable prose with `<mark class="match-text">` search hits, margin-note preview, and hover and focus actions (**Bookmark**, **Edit annotation**, **Decision**, **Action**, and **Segment actions** for **Merge with next**, **Retry clip**, and **Save clip**).

### Recording console, slash commands, and Mini HUD
- **Recording console (`.recording-console`).** Hairline-bounded header strip with audio-reactive `BrandMark`, live status label, `21px` mono timer, **Mini HUD**, **Pause** or **Resume**, **Stop**, live audio activity lanes, consent notice, and collapsible **Audio devices & speakers**.
- **Live scratchpad and markers (`.live-scratchpad`, `.capture-marks`).** Borderless `16px` textarea with **Carry over**, marker count, **+ Timestamp**, **Mark moment (`M`)**, and slash-command hint (`Start a line with /action, /decision, /question or /mark and press Enter.`). Below the textarea sit quick-add buttons (**+ Decision**, **+ Action**, **+ Question**) and a newest-first editable `.capture-list` where each marker row has a mono timestamp, category `<select>`, inline label `<input>`, and remove button.
- **Mini HUD (`.hud-recording`).** Framed `9px` plate combining status dot, `21px` clock, compact mic and system meters, **Pause**, **Stop**, **Expand**, quick-tag pills (**Key**, **Decision**, **Action**, **Question**), mark total, and a label input with flag submit button.

### Contextual Ask dock
- **Collapsed bar (`.ask-opener`).** Recessed `9px` button at the bottom of the home finder (**Ask across meetings…**) and ready meetings (**Ask this meeting…**).
- **Expanded panel (`.ask-pane`).** Shows scope selector (**All meetings** or **Current meeting**), **Clear**, **Collapse Ask** when docked, composer textarea with **Ask** or **Cancel**, starter questions, and completed answer turns shown once each request finishes. Each answer includes **Copy**, plus **Insert into notes** when docked to the currently open ready meeting (appends to the scratchpad, changes to **Inserted**, and switches to **My notes**), metadata, optional **Privacy shield (UU PDP)** pill, and clickable **Evidence** cards.

### Stage stepper and overlays
- **Stage stepper (`.stage-stepper`).** Six-step transcription pipeline (Load, Decode, VAD, Diarize, Echo, Transcribe) using dashed pending frames, ochre active dots, and mineral-sage checked steps connected by dashed-to-solid rules.
- **Dialogs and toasts (`.dialog`, `.toast`).** Native `<dialog>` modals (`10px` radius, `480px` standard or `650px` wide) split header, scrollable content, and right-aligned actions. `.toast` floats bottom-right (`18px`) in `--rail-bg` pill styling with `--float` shadow.

## Motion

During active recording, `BrandMark` scales its four wave bars with live mic and system audio RMS levels (`110ms ease-out`). In the sidebar and top bar, the active mark runs a single cycle (`animation-iteration-count: 1`). During transcription, notes generation, clip retry, transcript loading, and model downloads, the mark's four strokes contract in sequence and the bookmark settles back into place over a `1.6s` cycle. The queued state uses a static mark. Transcription shows a progress bar once a clip count is available.

Playback uses the same staggered stroke motion on the playing segment timestamp. The recording tally pulses during capture and stays still when paused. Saving a live marker or bookmark flashes `--mark-soft` for `480ms` (`mark-saved`), and panels enter with a `180ms` `panel-enter` fade and `3px` lift. Under `prefers-reduced-motion: reduce`, every animation, transition, and listening wave transform stops while status text and measured progress stay visible.

## Do's and don'ts

### Do
- Keep primary actions in obsidian ink (`#292923` light, `#f8f3e8` dark) so gallery ochre (`#b57420`), terracotta (`#b83a32`), and speaker pigments stay semantically distinct.
- Format every timestamp, duration, share percentage, match count, and keyboard shortcut hint in tabular `JetBrains Mono` (`.mono`, `<kbd>`).
- Separate review and recording regions on `#fffdf8` (`#242420` dark) with whitespace and `1px solid var(--line)` hairlines, keeping resting plates shadowless.
- Use dashed `1px` borders to mark provisional, queued, recovered, or outdated states (`.draft`, `.notes-outdated`, pending status pills, `.add-tag`, pending stepper stages).
- Keep `16x16` inline SVG icons at `1.6px` stroke with round caps and joins (`Icon.tsx`), reserving filled geometry for media transport and overflow icons (`record`, `stop`, `play`, `pause`, `more`).
- Preserve keyboard focus outlines (`2px solid var(--focus)`, `2px` offset) and disable animations cleanly under `prefers-reduced-motion: reduce`.

### Don't
- Do not introduce blue SaaS primary buttons, neon gradients, or glow effects that break the warm paper palette.
- Do not reintroduce a fixed dark sidebar in light mode; keep `--rail-*` bound to the active theme tokens.
- Do not use gallery ochre (`#b57420` or `#dda34c`) for generic primary buttons or decorative banners.
- Do not apply `--float` drop shadows to resting documents or utility plates like `.notes`, `.transcript`, `.player`, `.progress`, or `.status`.
- Do not place uppercase tracked eyebrow labels above section titles or substitute Unicode symbols for custom SVG icons.
- Do not strip right-side chevron clearance (`26px`) on custom `<select>` controls or hardcode colors outside the `:root` semantic token system.
