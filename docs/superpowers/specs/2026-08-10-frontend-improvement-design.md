# Technical Design Document: Meeting Annotator AI Frontend Improvement

**Date:** 2026-08-10  
**Status:** Approved by User  
**Topic:** Frontend Visual & Feature Improvement (Option A + B + C Overhaul)

---

## 1. Overview & Objectives

The goal of this task is to enhance the **Meeting Annotator AI** frontend interface across three core dimensions:
1. **Visual & Aesthetic Overhaul (Option A)**: Modern dark theme design with glassmorphism, responsive multi-mode layouts, vibrant glow accents, refined typography, and smooth micro-interactions.
2. **Live Transcript & Speaker UX (Option B)**: Real-time search/filtering across transcript segments, speaker avatar badges, quick inline speaker renaming, segment timestamp copy/share capabilities, and auto-scroll control.
3. **Interactive AI Notes & Productivity (Option C)**: Interactive Action Items (checkable completed/pending tasks), template preset switcher integration (`General Notes`, `Formal MoM`, `Executive Brief`, `Sprint Retrospective`), and layout view modes (`Split View`, `Transcript Focused`, `AI Notes Focused`).

---

## 2. Component Architecture & File Layout

```
frontend/src/
├── App.jsx                     # Core state hub, view mode switcher, action item status handler
├── index.css                   # Global design tokens, glassmorphism utilities, animations & theme
├── components/
│   ├── Header.jsx              # App header, view mode tab bar, connection status & multi-format exporter
│   ├── AudioControls.jsx       # Toolbar for audio source select, recording trigger, demo data, file upload
│   ├── AudioWaveform.jsx       # Canvas audio amplitude visualizer
│   ├── LiveTranscript.jsx      # Transcript stream with search bar, speaker badges, timestamps, auto-scroll
│   ├── LiveAnnotator.jsx       # AI notes panel with executive summary, interactive action items, key decisions
│   ├── SpeakerManager.jsx      # Modal for speaker mapping and renaming
│   ├── SettingsModal.jsx       # Modal for API configuration & target models
│   └── Toast.jsx               # Notification toast component
└── utils/
    ├── exportHelpers.js        # Multi-format report export handlers (PDF, Word, Markdown, JSON)
    └── demoData.js             # Sample transcript and AI annotation test datasets
```

---

## 3. Detailed Component Specifications

### 3.1 Design System & CSS (`index.css`)
- **Theme Palette**: Deep dark background (`#0b0f19`), glass cards (`rgba(17, 24, 39, 0.75)` with `backdrop-filter: blur(16px)`), primary accent indigo (`#6366f1`), secondary emerald (`#10b981`), purple accent (`#8b5cf6`), and rose recording pulse (`#f43f5e`).
- **Speaker Badge Colors**: Distinct background and text color tokens for Speaker 0 through 5.
- **View Transitions & Animations**: Smooth slide-in for transcript items, pulse ring for recording, hover glow transitions for interactive elements.
- **Responsive Layout**: Full support for Desktop (>1024px split grid), Tablet (768px - 1023px stacked grid), and Mobile (<767px single column).

### 3.2 Main Layout & View Modes (`App.jsx`)
- **State Additions**:
  - `viewMode`: `'split' | 'transcript' | 'notes'` (default: `'split'`).
  - `searchQuery`: string for filtering transcript text.
  - `completedTaskIds`: Set/Array of completed action item indices/IDs.
- **View Mode Switching**:
  - `split`: Renders transcript and AI notes side-by-side in a 2-column grid.
  - `transcript`: Expands `LiveTranscript` to full width.
  - `notes`: Expands `LiveAnnotator` to full width.

### 3.3 Header Component (`Header.jsx`)
- **View Mode Control**: Tab group in header to toggle between Split, Transcript, and AI Notes views.
- **Connection & Audio Viz**: Live indicator status with color-coded dot (connected, recording, disconnected) alongside dynamic `AudioWaveform`.
- **Speaker & Settings Buttons**: Quick access triggers for `SpeakerManager` and `SettingsModal`.
- **Multi-Format Export Dropdown**: Dropdown menu for downloading PDF, Word (.docx), Markdown (.md), and JSON reports.

### 3.4 Live Transcript Component (`LiveTranscript.jsx`)
- **Search Bar**: Input field at top of panel to filter segments in real-time by keyword or speaker name.
- **Speaker Badging**: Color-coded speaker badge with quick inline "Ubah Nama" (Rename) button.
- **Timestamp & Quick Copy**: Formatted time tag (`HH:MM:SS`) and copy-to-clipboard button per segment.
- **Empty State**: Elegant state graphic when no audio is recording or loaded, with CTA to start recording or load demo.

### 3.5 Live Annotator Component (`LiveAnnotator.jsx`)
- **Executive Summary Card**: Styled highlight card displaying high-level meeting brief and overall sentiment badge.
- **Template Switcher**: Live dropdown selector (`General Notes`, `Formal MoM`, `Executive Brief`, `Sprint Retrospective`).
- **Interactive Action Items**:
  - Checkbox per task item allowing users to mark tasks as Completed or Pending in real-time.
  - Task assignee badge and deadline badge.
  - Filter toggle to view `All Tasks`, `Pending Only`, or `Completed Only`.
- **Key Decisions & Topics**: Styled bulleted list and topic cards.
- **Sprint Retrospective Section**: Two-column breakdown of "What Went Well" (emerald background) and "What Needs Improvement" (amber background) when retro template is active.

---

## 4. Verification Plan

### Manual Verification
1. Launch dev server using `npm run dev` in `frontend/`.
2. Test loading demo data ("Muat Data Demo") to verify UI populates with mock transcript and AI notes.
3. Test layout mode switcher (Split View, Transcript Only, AI Notes Only) to ensure smooth layout transitions.
4. Test real-time search filter in `LiveTranscript`.
5. Test checking/unchecking action items in `LiveAnnotator`.
6. Test Export buttons (Markdown, JSON, Docx, PDF) to verify output generation.
7. Test Speaker Manager modal and inline speaker renaming.

---

## 5. Risk Assessment & Mitigations

- **Risk**: Dynamic state additions (like task completion tracking) breaking export functions if data structure changes.  
  **Mitigation**: Pass updated completed status seamlessly to export helpers without altering raw backend payload schema.
- **Risk**: Glassmorphism performance on lower-end GPU devices.  
  **Mitigation**: Use hardware-accelerated CSS properties (`transform`, `opacity`, standard `backdrop-filter`).

