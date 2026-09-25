# Speaker Diarization Word-Level Splitting Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement word-level speaker splitting in `DeepgramStreamingService` so that multi-speaker turns within a single Deepgram frame are accurately split into distinct, speaker-attributed transcript segments.

**Architecture:** Parse `words` array from Deepgram WebSocket `Results` payload, group contiguous words by `speaker` tag, and emit separate transcript events per speaker group.

**Tech Stack:** Python 3.14, FastAPI WebSocket, Deepgram Streaming API (`websockets`), Pytest / unittest.

---

### Task 1: Refactor `_listen_loop` in `stt_deepgram.py` for Word-Level Speaker Grouping

**Files:**
- Modify: `backend/app/services/stt_deepgram.py:65-115`
- Test: `tests/test_stt_deepgram.py`

- [ ] **Step 1: Write a unit test verifying word-level speaker splitting**

Create test file `tests/test_stt_deepgram.py`:

```python
import pytest
import asyncio
from backend.app.services.stt_deepgram import DeepgramStreamingService

@pytest.mark.asyncio
async def test_word_level_speaker_splitting():
    received_payloads = []

    async def mock_callback(payload):
        received_payloads.append(payload)

    svc = DeepgramStreamingService(on_transcript_callback=mock_callback)

    # Mock payload with 2 speakers in a single Deepgram frame
    words = [
        {"word": "Halo", "speaker": 0},
        {"word": "selamat", "speaker": 0},
        {"word": "pagi", "speaker": 0},
        {"word": "juga", "speaker": 1},
        {"word": "Budi", "speaker": 1}
    ]
    
    sub_segments = svc.group_words_by_speaker(words, alt_transcript="Halo selamat pagi juga Budi", is_final=True)
    
    assert len(sub_segments) == 2
    assert sub_segments[0]["speaker"] == "Speaker 0"
    assert sub_segments[0]["transcript"] == "Halo selamat pagi"
    assert sub_segments[1]["speaker"] == "Speaker 1"
    assert sub_segments[1]["transcript"] == "juga Budi"
```

- [ ] **Step 2: Run test to verify it fails**

Run: `./.venv/bin/python -m pytest tests/test_stt_deepgram.py`
Expected: FAIL with `AttributeError: 'DeepgramStreamingService' object has no attribute 'group_words_by_speaker'`

- [ ] **Step 3: Implement `group_words_by_speaker` and update `_listen_loop`**

In `backend/app/services/stt_deepgram.py`:

```python
    def group_words_by_speaker(self, words: list, alt_transcript: str, is_final: bool) -> list:
        """Groups contiguous words by speaker tag into distinct transcript segments."""
        if not words:
            return [{
                "transcript": alt_transcript.strip(),
                "speaker": "Speaker 0",
                "speaker_id": 0,
                "is_final": is_final,
                "confidence": 0.0,
                "words": []
            }]

        groups = []
        current_speaker = words[0].get("speaker", 0)
        current_words = []

        for w in words:
            spk = w.get("speaker", 0)
            if spk == current_speaker:
                current_words.append(w)
            else:
                text = " ".join([item.get("word", "") for item in current_words]).strip()
                if text:
                    groups.append({
                        "transcript": text,
                        "speaker": f"Speaker {current_speaker}",
                        "speaker_id": current_speaker,
                        "is_final": is_final,
                        "confidence": 0.95,
                        "words": current_words
                    })
                current_speaker = spk
                current_words = [w]

        if current_words:
            text = " ".join([item.get("word", "") for item in current_words]).strip()
            if text:
                groups.append({
                    "transcript": text,
                    "speaker": f"Speaker {current_speaker}",
                    "speaker_id": current_speaker,
                    "is_final": is_final,
                    "confidence": 0.95,
                    "words": current_words
                })

        return groups
```

And update `_listen_loop` in `stt_deepgram.py`:

```python
                alternatives = channel.get("alternatives", [])
                if alternatives:
                    alt = alternatives[0]
                    transcript = alt.get("transcript", "")
                    is_final = data.get("is_final", False)
                    words = alt.get("words", [])

                    if transcript.strip():
                        sub_segments = self.group_words_by_speaker(words, transcript, is_final)
                        for result_payload in sub_segments:
                            if self.on_transcript_callback:
                                if asyncio.iscoroutinefunction(self.on_transcript_callback):
                                    await self.on_transcript_callback(result_payload)
                                else:
                                    self.on_transcript_callback(result_payload)
```

- [ ] **Step 4: Run test to verify it passes**

Run: `./.venv/bin/python -m pytest tests/test_stt_deepgram.py`
Expected: PASS

---

### Task 2: Verify End-to-End WebSocket Router Behavior & Live Streaming

- [ ] **Step 1: Run end-to-end Python test script with mock WebSocket payload**

Run: `./.venv/bin/python -c "
import asyncio
from backend.app.services.stt_deepgram import DeepgramStreamingService

svc = DeepgramStreamingService()
words = [{'word': 'Halo', 'speaker': 0}, {'word': 'iya', 'speaker': 1}]
segs = svc.group_words_by_speaker(words, 'Halo iya', True)
print('Sub-segments output:', segs)
assert len(segs) == 2
"
`
Expected: Sub-segments output with 2 segments (`Speaker 0` and `Speaker 1`).
