# Echo cancellation for online meetings

**Date:** 2026-10-03
**Status:** Implemented (long-recording check pending, §7)
**Builds on:** `2026-09-27-online-meetings-design.md` (sub-project 2b dual-track final pass)

## 1. Purpose

In an online meeting on a laptop without headphones, the microphone also picks up the remote participants from the laptop speakers. The 2b final pass removes this echo only at text level (`dual.rs`). It drops a mic segment when the segment overlaps system speech and repeats its words. Echo that ASR transcribes differently slips through (smoke test 2026-10-03: "Hai awy Madiun" for "Ngawi, Madiun" labelled `Saya`), and the owner's words spoken over a remote speaker can't be separated at all.

The app already records the remote side cleanly as `system.wav`, which is the reference an acoustic echo canceller needs. This work cancels the echo from the microphone track before the final pass looks for the owner's speech in it (as built, Whisper still transcribes the raw mic, §8).

A spike on meeting `1791001848701` with WebRTC AEC3 (LiveKit's `AudioProcessingModule` from Python) lowered the echo by about 20 dB (mic RMS during remote speech fell from ~500 to ~50) and left the owner's speech within 1 dB; the leaked `Saya` echo segment disappeared from the final transcript.

## 2. Scope

In scope:
- Echo cancellation of the microphone track in the dual-track final pass, with `system.wav` as the far-end reference.
- Optional noise suppression and automatic gain control in the same step, kept only if they measurably help (§6).
- A scripted test recording and a measurement tool that pick the defaults for echo cancellation and for the ASR language (`id` vs `auto`).

Out of scope:
- Echo cancellation in the live draft (user decision 2026-10-03: final transcript only).
- Single-track recordings (In person, imported files).
- `playback.wav`: it stays the sum of the original tracks.
- Headsets and AirPods as output devices (unchanged 2b limitation).

## 3. Decisions (confirmed with the user)

| Topic | Decision |
|---|---|
| Where AEC runs | Final pass only |
| Library | `sonora` (pure-Rust port of WebRTC audio processing, AEC3), provided it matches the spike (§7 step 1); otherwise the C++ wrapper `webrtc-audio-processing` |
| Text-level echo filter | Kept as a second layer after AEC |
| Measuring success | A scripted recording made by the user (§6); kept on the user's machine, never committed |
| ASR language | Measured on the same recording; `auto` replaces `id` only under the rule in §6 |

## 4. Design

### 4.1 `annotator-core`: module `aec`

```rust
pub enum EchoCancel { Off, Aec, Full }

/// Removes the far-end signal `reference` from `mic`. Both are 16 kHz mono of equal length.
pub fn cancel_echo(mic: &[f32], reference: &[f32], mode: EchoCancel, cancel: &CancelToken) -> Result<Vec<f32>>;
```

- Processes 10 ms frames (160 samples). Each `reference` frame is fed as the render (far-end) stream, then the matching `mic` frame is processed as the capture stream. The output has the same length as `mic`; a final partial frame passes through unchanged.
- `Aec` enables echo cancellation and the high-pass filter. `Full` adds noise suppression and automatic gain control. `Off` returns `mic` unchanged.
- Checks `cancel` about every 10 s of audio.

### 4.2 Pipeline

- `pipeline::Options` gains `echo: EchoCancel`. Its default is the mode chosen in §6 (`Full`, see §8).
- In the dual-track branch of `pipeline::run`, after both tracks are loaded and padded to the same length, the pipeline emits `Event::Stage("echo")` and computes `cancel_echo(&mic, &system, opts.echo, cancel)?`. `owner_segments` finds speech (VAD, clip boundaries) in the cleaned mic but transcribes the raw mic (§8, "Raw mic for ASR"). When `opts.echo` is `Off`, neither the stage event nor the call happens.
- `dual::remove_echo` stays where it is.

### 4.3 CLI and app

- CLI `transcribe` gains `--echo-cancel off|aec|full` (default: the pipeline default). It only affects runs with `--system`.
- The app uses the pipeline default; it has no setting for it.
- The UI's stage list gains `echo: "Removing echo"`.

## 5. Edge cases

| Case | Handling |
|---|---|
| Empty or all-zero system track | Already dropped at Stop and in crash recovery (2b fix of 2026-10-03), so the meeting is single-track and AEC doesn't run |
| Headphones (no echo in the mic) | AEC must keep the mic within 1 dB of its input; covered by a test with an unrelated reference (§7) |
| Long meetings | AEC must take at most 1 % of the audio duration (about 36 s per hour) |
| Clock drift between microphone and output device | AEC3's delay estimator follows small drift. Risk: this is not yet checked on a recording longer than a few minutes. It is checked on a 10-minute recording before the work is merged (§7 step 5) |
| Recovered recordings | Same dual-track path; nothing special |

## 6. Measurement

### 6.1 Script

Committed as `eval/echo/script.txt`, one sentence per line, `id:` or `mix:` marking the class:

```
id: Selamat pagi semuanya, hari ini kita bahas laporan penjualan bulan lalu.
id: Angka di wilayah timur naik sekitar dua belas persen dibanding kuartal sebelumnya.
mix: Tolong kirim the updated deck sebelum meeting jam tiga sore nanti.
id: Saya rasa kita perlu menambah dua orang lagi di tim gudang.
mix: Next step-nya, Rina akan follow up dengan vendor soal timeline pengiriman.
```

### 6.2 Recording protocol

Online mode, laptop speakers, no headphones, about 90 s:
1. Start a YouTube video with speech, then press Record; let the video play alone for 20 s.
2. Pause the video; read sentences 1 and 2 (owner speech without echo).
3. Resume the video; read sentences 3 and 4 while it plays (owner speech over echo).
4. Pause the video; read sentence 5; press Stop.

The recording stays in the app's meetings folder and is never committed.

### 6.3 Tool

`eval/meeting_eval/echo.py`, run from `eval/` with `uv run python -m meeting_eval.echo --cli ../target/release/annotator --meeting <folder>` (needs `OPENROUTER_API_KEY`):
- Runs the CLI on the meeting's `audio.wav` and `system.wav` for each combination of `--echo-cancel off|aec|full` and `--lang id|auto` (six runs).
- Joins the `Saya` segments in time order and scores them against the script. The text is normalized with `metrics.normalize_text` and aligned by the tool's own Levenshtein backtrace, so errors can be attributed per sentence. It reports WER overall, WER per class (`id`, `mix`), and the number of inserted words (leaked echo). Per-class WER comes from the single word alignment of the whole script against the hypothesis: each substitution or deletion counts for the sentence of its reference word, and each insertion for the sentence of the nearest preceding reference word.
- Prints one table; the chosen numbers are recorded in this spec under "As built".

### 6.4 Choosing defaults

- **Echo:** the mode with the lowest overall `Saya` WER; if `Aec` is within 1 point of `Full`, `Aec` wins (simpler, no gain changes).
- **Language:** `auto` becomes the default only if it lowers the `mix` WER and raises the `id` WER by no more than 1 point; otherwise `id` stays.

## 7. Testing and rollout order

1. **Library check:** run `sonora` on meeting `1791001848701` (the spike recording) through a throwaway example and compare with the spike: echo reduction of at least 15 dB during remote-only speech and under 1 dB change during owner-only speech, at no more than 1 % of the audio duration. If it falls short, switch to `webrtc-audio-processing` before continuing.
2. **Unit tests (`aec`, synthetic audio):**
   - Owner signal plus the reference delayed by 40 ms at 30 % gain: after `Aec`, energy in reference-only stretches drops by at least 15 dB; owner-only stretches change by less than 1 dB.
   - Unrelated reference that never appears in the mic: output within 1 dB of the input.
   - `Off` returns the input unchanged; output length always equals input length.
3. **Pipeline test:** the dual-track path emits the `echo` stage and calls AEC; the single-track path doesn't.
4. **Measurement:** the user makes the scripted recording (§6.2); the tool picks the defaults (§6.4).
5. **Manual check in the app:** an Online meeting through laptop speakers shows no echo segments under `Saya`; a 10-minute Online meeting shows no echo returning towards its end (clock drift, §5); plus the pending 2b checks (all-zero system track, Wi-Fi off).

## 8. As built

- **Library:** `sonora` 0.2 with `TransparentModeType::Hmm`. The default (Legacy) detector suppressed a mic the reference never reaches (headphones) by about 20 dB for the first 5 to 10 s; Hmm settles within about 2 s, then leaves the mic within 0.7 dB. Spike recording: echo -23.0 dB and -16.8 dB, owner speech -0.4 dB, RTF 0.004 to 0.006 (release build).
- **Double talk:** while the owner and the far end speak at once, AEC3's suppressor also lowers the owner's speech (about 6.5 dB on synthetic bursts). In the scripted recording this cut words from sentences 3 and 4 in every AEC mode, and the first word after the video paused ("Next") was lost under `aec`.
- **Scripted recording (2026-10-03, 54 s, meeting `1791007178649`), three runs of `meeting_eval.echo`:**

  | echo | lang | WER (3 runs) | inserted words |
  |---|---|---|---|
  | off | id | 92.9 / 92.9 / 92.9 % | 42 |
  | off | auto | 30.4 / 30.4 / 92.9 % | 7 / 7 / 42 |
  | aec | id | 41.1 % (all runs) | 6 |
  | aec | auto | 39.3 / 37.5 / 39.3 % | 5 |
  | full | id | 35.7 % (all runs) | 2-3 |
  | full | auto | 35.7 / 33.9 / 35.7 % | 1-2 |

  Without AEC, the 15 s of video speech before sentence 1 is transcribed a second time as `Saya` (the text-level filter catches it only in some runs, since OpenRouter's output varies). With AEC that leak is gone; a residual "Terima kasih." (Whisper's silence hallucination) remains once or twice. Numbers in the script ("dua belas persen", "dua", "tiga") come back as digits in every variant, which adds about 6 errors to every row.
- **Raw mic for ASR (2026-10-03):** since AEC cuts the owner during double talk, the owner path now runs VAD on the cleaned mic and Whisper on the raw mic. Clip boundaries still come from the cleaned mic, so stretches with only far-end speech are never sent. Three runs of `meeting_eval.echo` on the same recording:

  | echo | lang | WER (3 runs) | inserted words |
  |---|---|---|---|
  | aec | id | 35.7 % (all runs) | 6 |
  | aec | auto | 35.7 / 32.1 / 35.7 % | 5-6 |
  | full | id | 28.6 / 30.4 / 28.6 % | 2-3 |
  | full | auto | 28.6 % (all runs) | 2 |

  `mix` WER under `full` fell from 36.4 % to 27.3 % (sentence 3 now reads "Tolong kirim update tag sebelum meeting jam 3 sore nanti"). Throwaway variants measured before the change: padding clips by 0.5 s and merging gaps up to 2 s gained at most 2 points but doubled the inserted words; a merge gap of 1.5 to 2 s alone made no difference. `full` stays the default because with `aec` the VAD takes residual echo for owner speech. `off` rows are unchanged (raw mic for both).
- **Defaults chosen (§6.4):** echo `full` (lowest WER, more than 1 point below `aec`); language stays `id` (`auto` never lowered the `mix` WER: 22.7 / 31.8 / 36.4 % per echo mode, identical to `id`). One recording of one speaker; re-measure when more scripted recordings exist.
- **In-app check (2026-10-03, debug bundle of a57f448):** an Online meeting through laptop speakers (meeting `1791010533624`, 75 s) put all video speech under `spk0`/`spk1` and only the owner under `Saya`; Stop stayed responsive and the "Removing echo" stage showed. The tracks lined up within 100 ms at each video restart. Double talk (meeting `1791010882956`, 13 s): the owner's sentence came out as "Tolong kirim laporan keuangan sebelum rapat jam 3 sore, saya rasa gitu. / 2 orang di tim" with no echo under `Saya`; "kita perlu menambah" and "gudang" were lost because the suppressor hid them from VAD. Microphone permission off: the "access is off" pane appeared and the mic worked again once re-enabled, but the zero-filled 2 s recording stayed in the library as an empty meeting (fixed the same day: such a recording is now deleted at Stop).
- **Drift check (2026-11-17, debug bundle of 07b7419, issue #8):** an 11.6-minute Online recording through laptop speakers (meeting `1794916051939`, 695 s) with marker sounds played from the speakers. Cross-correlating the tracks at 22 markers put the microphone 45 to 65 ms behind the system track from the first marker (5.7 s) to the last (660 s), with no trend; the spread is measurement noise and the constant part is output latency plus the acoustic path, which AEC3's delay estimator covers. Track lengths differed by 36 ms. No alignment code is needed.
- **Postponed (user decision 2026-10-03):** the Wi-Fi-off check of 2b. The permission-off check passed: meeting `1791007919581` kept only the mic (`system.wav` without samples) and was transcribed with `spk0`, not `Saya`.
