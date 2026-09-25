# Design Specification: Word-Level Speaker Splitting for Enhanced Diarization

## Overview
This specification details the implementation of word-level speaker splitting in the `DeepgramStreamingService` of the Live Meeting Annotator. The goal is to accurately detect and group rapid speaker transitions during live meetings by parsing word-level diarization tags from Deepgram responses rather than forcing an entire utterance into a single dominant speaker tag.

## Problem Statement
Deepgram returns transcription frames containing an array of `words`, where each word object has a `speaker` integer attribute indicating who uttered that specific word. 

Currently, `DeepgramStreamingService._listen_loop` calculates a single dominant `speaker_id` for the entire frame using `max(set(speakers), key=speakers.count)`. When two or more individuals speak in short succession within the same frame (e.g. Speaker 0 says "I agree" and Speaker 1 immediately replies "Great, let's proceed"), the entire block is wrongly attributed to only one speaker.

## Proposed Architecture

```
                       +-------------------------------+
                       | Deepgram Live WebSocket Frame |
                       +---------------+---------------+
                                       |
                                       v
                       +---------------+---------------+
                       | Parse `words` array in frame  |
                       +---------------+---------------+
                                       |
                   +-------------------+-------------------+
                   | Group contiguous words by `speaker`   |
                   +-------------------+-------------------+
                                       |
                 +---------------------+---------------------+
                 | Emit payload per speaker sub-segment       |
                 +---------------------+---------------------+
                                       |
                                       v
                       +---------------+---------------+
                       | `websocket.py:handle_stt_`    |
                       | `result()` -> Broadcast WS    |
                       +-------------------------------+
```

## Detailed Changes

### 1. Backend Service: `backend/app/services/stt_deepgram.py`

- Modify `_listen_loop()` to split incoming `alternatives[0]['words']` into distinct sub-segments whenever the `speaker` property changes.
- Group consecutive words with the same `speaker` into a single sub-segment.
- Join the words of each sub-segment into a text string.
- Emit a `result_payload` for each sub-segment:
  ```python
  {
      "transcript": sub_segment_text,
      "speaker": f"Speaker {speaker_id}",
      "speaker_id": speaker_id,
      "is_final": is_final,
      "confidence": alt.get("confidence", 0.0),
      "words": sub_segment_words
  }
  ```
- Handle fallback when `words` array is missing or empty (default to `Speaker 0` with full `transcript` text).

### 2. Backend Router: `backend/app/routers/websocket.py`

- `handle_stt_result`: Keep existing mapping logic to translate `speaker_raw` (e.g., `"Speaker 0"`) to custom speaker names stored in `self.speaker_map`.
- Broadcast each sub-segment to frontend via `TRANSCRIPT_UPDATE` event.

### 3. Verification & Testing

- Run unit test script sending multi-speaker PCM audio / mock Deepgram frames with alternating `speaker` tags.
- Verify sub-segments are created with distinct `Speaker 0`, `Speaker 1` attributes.
- Test live meeting session to verify real-time speaker separation.
