# Frontend Improvement Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Transform the Meeting Annotator AI frontend into a high-performance, polished, multi-mode interface with live transcript search, interactive action item management, custom speaker tags, and dynamic layout modes (Split View, Focused Transcript, Focused AI Notes).

**Architecture:** Update React components (`Header`, `LiveTranscript`, `LiveAnnotator`, `App`) to support layout view mode switching, live keyword filtering, stateful task status toggling, and enhanced CSS glassmorphic tokens.

**Tech Stack:** React 18, Vite, Lucide React icons, Vanilla CSS3 (Glassmorphism & animations).

---

### Task 1: CSS Design Tokens & Glassmorphism Utility Updates

**Files:**
- Modify: `frontend/src/index.css`

- [ ] **Step 1: Update design tokens and glassmorphism styling in `frontend/src/index.css`**

Add new color variables for task statuses, view mode tabs, search input styling, and animation utilities:

```css
/* Add to frontend/src/index.css */
:root {
  --status-pending: #f59e0b;
  --status-done: #10b981;
  --tab-active-bg: linear-gradient(135deg, #6366f1, #8b5cf6);
}

.view-mode-tabs {
  display: inline-flex;
  background: rgba(0, 0, 0, 0.35);
  border: 1px solid var(--border-color);
  padding: 3px;
  border-radius: var(--radius-md);
  gap: 2px;
}

.view-mode-tab {
  padding: 6px 14px;
  font-size: 0.8rem;
  font-weight: 500;
  color: var(--text-secondary);
  border: none;
  background: transparent;
  border-radius: var(--radius-sm);
  cursor: pointer;
  transition: all 0.2s ease;
}

.view-mode-tab.active {
  background: var(--accent-primary);
  color: white;
  font-weight: 600;
  box-shadow: 0 2px 8px rgba(99, 102, 241, 0.4);
}

.action-item-card {
  background: rgba(255, 255, 255, 0.03);
  border: 1px solid var(--border-color);
  border-radius: var(--radius-md);
  padding: 12px 16px;
  transition: border-color 0.2s ease, background 0.2s ease;
}

.action-item-card:hover {
  border-color: rgba(99, 102, 241, 0.3);
  background: rgba(255, 255, 255, 0.05);
}

.action-item-card.completed {
  opacity: 0.65;
  border-color: rgba(16, 185, 129, 0.2);
}

.search-input {
  background: rgba(0, 0, 0, 0.35);
  border: 1px solid var(--border-color);
  color: var(--text-primary);
  padding: 6px 12px;
  border-radius: var(--radius-sm);
  font-size: 0.8rem;
  outline: none;
  transition: border-color 0.2s ease;
}

.search-input:focus {
  border-color: var(--accent-primary);
  box-shadow: 0 0 10px rgba(99, 102, 241, 0.25);
}
```

- [ ] **Step 2: Verify Vite CSS compilation**

Run: `cd frontend && npm run build`
Expected: Build passes without CSS syntax errors.

- [ ] **Step 3: Commit**

```bash
git add frontend/src/index.css
git commit -m "style: update glassmorphism tokens, view mode tab styles, and action item cards"
```

---

### Task 2: View Mode Switcher in Header Component

**Files:**
- Modify: `frontend/src/components/Header.jsx`

- [ ] **Step 1: Update `Header.jsx` to render View Mode Tabs**

In corporate top bar, add the `viewMode` switcher (`Split View`, `Transcript Only`, `AI Notes`):

```jsx
// In Header.jsx:
import { LayoutGrid, MessageSquare, Sparkles } from 'lucide-react';

export default function Header({ 
  connectionStatus, 
  isRecording, 
  audioLevel, 
  onOpenSettings, 
  onOpenSpeakerManager,
  onExportMarkdown,
  onExportPdf,
  onExportDocx,
  onExportJson,
  speakerCount,
  viewMode = 'split',
  onSelectViewMode
}) {
  // Add view-mode tab bar in the center header section
  // render <div className="view-mode-tabs"> with Split, Transcript, Notes buttons
}
```

- [ ] **Step 2: Test Header compilation**

Run: `cd frontend && npm run build`
Expected: Successful build.

- [ ] **Step 3: Commit**

```bash
git add frontend/src/components/Header.jsx
git commit -m "feat(header): add view mode tabs switcher and polish multi-format exporter"
```

---

### Task 3: Live Search & Enhanced Badges in LiveTranscript

**Files:**
- Modify: `frontend/src/components/LiveTranscript.jsx`

- [ ] **Step 1: Add Search Bar and Highlight Filter to `LiveTranscript.jsx`**

Add local state `searchQuery` and `filterSpeaker`, rendering a search input header and highlighting matching segments:

```jsx
// In LiveTranscript.jsx:
import { Search, Copy, Check } from 'lucide-react';

// Add search filtering logic over `segments`
// Add segment copy button logic: navigator.clipboard.writeText(seg.transcript)
```

- [ ] **Step 2: Test LiveTranscript compilation**

Run: `cd frontend && npm run build`
Expected: Build succeeds.

- [ ] **Step 3: Commit**

```bash
git add frontend/src/components/LiveTranscript.jsx
git commit -m "feat(transcript): add live keyword search filter and segment copy-to-clipboard button"
```

---

### Task 4: Interactive Action Items & Status Tracking in LiveAnnotator

**Files:**
- Modify: `frontend/src/components/LiveAnnotator.jsx`

- [ ] **Step 1: Update `LiveAnnotator.jsx` to render checkable action items**

Add interactive checkbox for action items and filter pills (`Semua`, `Pending`, `Selesai`):

```jsx
// In LiveAnnotator.jsx:
// Add prop `completedTaskIds`, `onToggleTaskStatus`
// Render checkbox <input type="checkbox" checked={completedTaskIds.includes(idx)} onChange={() => onToggleTaskStatus(idx)} />
// Add line-through text decoration when checked.
```

- [ ] **Step 2: Test LiveAnnotator compilation**

Run: `cd frontend && npm run build`
Expected: Build succeeds.

- [ ] **Step 3: Commit**

```bash
git add frontend/src/components/LiveAnnotator.jsx
git commit -m "feat(annotator): add interactive checkable action items and task status filter pills"
```

---

### Task 5: State Assembly & View Mode Wiring in App Component

**Files:**
- Modify: `frontend/src/App.jsx`

- [ ] **Step 1: Wire viewMode and task status state into `App.jsx`**

Manage `viewMode` (`'split' | 'transcript' | 'notes'`) and `completedTaskIds` in `App.jsx`:

```jsx
const [viewMode, setViewMode] = useState('split');
const [completedTaskIds, setCompletedTaskIds] = useState([]);

const handleToggleTaskStatus = (taskIndex) => {
  setCompletedTaskIds(prev => 
    prev.includes(taskIndex) 
      ? prev.filter(id => id !== taskIndex)
      : [...prev, taskIndex]
  );
};
```

Pass `viewMode` to `Header` and adjust grid template columns depending on `viewMode`:
- `split`: `gridTemplateColumns: 'repeat(auto-fit, minmax(450px, 1fr))'`
- `transcript`: `LiveTranscript` full width, `LiveAnnotator` hidden.
- `notes`: `LiveAnnotator` full width, `LiveTranscript` hidden.

- [ ] **Step 2: Test full Vite build**

Run: `cd frontend && npm run build`
Expected: Build passes with zero errors.

- [ ] **Step 3: Commit**

```bash
git add frontend/src/App.jsx
git commit -m "feat(app): integrate view mode switcher and task status tracking in App component"
```

---

### Task 6: End-to-End Verification

**Files:**
- None (verification phase)

- [ ] **Step 1: Build preview bundle**

Run: `cd frontend && npm run build`
Expected: `dist/` directory generated successfully.

- [ ] **Step 2: Verify UI in dev server**

Run dev server and test demo data loading, searching transcript, toggling tasks, changing view modes, and exporting markdown/PDF.

