# Spesifikasi Desain: Penyempurnaan Live Meeting Annotator

**Tanggal:** 10 Agustus 2026  
**Status:** Disetujui (Approved)  
**Topik:** Penyempurnaan Fitur Paket Lengkap (Upload Audio, Template Notulensi AI Gemini, Visualizer Waveform, & Ekspor PDF/DOCX/Markdown)

---

## 1. Ringkasan & Tujuan

Project **Live Meeting Annotator** akan disempurnakan dengan 5 pilar fitur utama:
1. **Pengunggahan & Pemrosesan File Audio (Audio Upload)**: Mendukung upload file rekaman rapat (`.mp3`, `.wav`, `.m4a`, `.webm`, `.ogg`) untuk ditranskripsi dan dianotasi secara otomatis tanpa harus merekam ulang via mikrofon.
2. **Template Notulensi AI Gemini (Custom Summary Templates)**: Kemampuan memilih format notulensi rapat yang diinginkan:
   - `Formal MoM` (Minutes of Meeting resmi)
   - `Executive Brief` (Ringkasan eksekutif strategis)
   - `Sprint Retrospective` (Review sprint: baik, perlu ditingkatkan, tindakan)
   - `General Notes` (Notulensi umum default)
3. **Visualizer Waveform Audio Interaktif**: Komponen grafik gelombang suara real-time berbasis HTML5 Canvas yang responsif menggantikan indikator volume DB sederhana.
4. **Ekspor Multi-Format Profesional**: Ekspor notulensi & transkrip ke **PDF**, **DOCX (Word)**, **Markdown**, dan **JSON**.
5. **Ketersediaan & Resilience**: Notifikasi Toast interaktif untuk pesan/error dan Auto-Reconnect WebSocket otomatis saat koneksi terputus.

---

## 2. Arsitektur & Perubahan Komponen

### A. Backend (`backend/app/`)

#### 1. `backend/app/services/annotator.py`
- Menambahkan parameter `template_type` pada `generate_annotations(transcript_segments, template_type="general")`.
- Memperluas `ANNOTATION_PROMPT` dengan instruksi prompt khusus sesuai template yang dipilih:
  - **formal_mom**: Menghasilkan agenda rapat, keputusan resmi, action items terstruktur, dan poin diskusi formal.
  - **executive**: Menghasilkan 3 paragraf ringkasan eksekutif, poin strategis, dan potensi risiko.
  - **sprint_retro**: Menghasilkan poin *What Went Well*, *What Needs Improvement*, dan *Action Items*.
  - **general**: Format notulensi standar.

#### 2. `backend/app/routers/meeting.py`
- Menambahkan REST endpoint `POST /api/meeting/upload-transcribe`:
  - Menerima file audio multipart/form-data.
  - Memproses audio via Deepgram REST API atau Local Whisper service.
  - Mengembalikan transkrip lengkap ber-diarization beserta anotasi Gemini AI.
- Menambahkan REST endpoints `/api/meeting/export/pdf` dan `/api/meeting/export/docx` (atau memproses format terstruktur untuk frontend downloader).

#### 3. `backend/app/routers/websocket.py`
- Menambahkan penanganan pesan WS command `SET_TEMPLATE` untuk memperbarui template notulensi secara live.
- Menambahkan pesan heartbeat `PING`/`PONG` periodik untuk mendeteksi koneksi terputus.

---

### B. Frontend (`frontend/src/`)

#### 1. `frontend/src/components/AudioWaveform.jsx` (Komponen Baru)
- Visualizer visual gelombang suara real-time berbasis Canvas HTML5.
- Menggunakan `AnalyserNode` dari Web Audio API saat merekam atau memutar file audio.

#### 2. `frontend/src/components/AudioControls.jsx`
- Menambahkan tombol **"Upload File Audio"** dengan file picker input (`accept="audio/*"`).
- Menampilkan progress indicator saat file audio sedang diunggah & diproses.

#### 3. `frontend/src/components/LiveAnnotator.jsx`
- Menambahkan UI **Template Selector Dropdown** pada header panel Notulensi AI.
- Memungkinkan pengguna berpindah template secara live (`Formal MoM`, `Executive Brief`, `Sprint Retrospective`, `General`).

#### 4. `frontend/src/utils/exportHelpers.js`
- Memperluas utilitas ekspor dengan:
  - `downloadMarkdownReport()` (sudah ada)
  - `downloadJsonReport()`
  - `downloadPdfReport()` (Format cetak PDF berdesain rapi)
  - `downloadDocxReport()` (Dokumen Word terstruktur dengan header & tabel)

#### 5. `frontend/src/components/Toast.jsx` & `frontend/src/hooks/useToast.js` (Komponen Baru)
- Notifikasi floating toast untuk pesan sukses, peringatan (misal API key belum diisi), dan error sistem.

#### 6. `frontend/src/hooks/useAudioRecorder.js`
- Menambahkan logika auto-reconnect WebSocket dengan exponential backoff (hingga 5x percobaan ulang).
- Mengintegrasikan pemrosesan file audio upload.

---

## 3. Alur Data (Data Flow)

```mermaid
sequenceDiagram
    participant User as Pengguna (Frontend)
    participant WS as WebSocket / REST API
    participant STT as STT Engine (Deepgram / Whisper)
    participant Gemini as Gemini AI Service

    alt Live Recording / Audio Upload
        User->>WS: Mengirim Chunk Audio / Upload File
        WS->>STT: Transkripsi & Diarization Pembicara
        STT-->>WS: Segmen Transkrip (Speaker + Teks)
        WS-->>User: TRANSCRIPT_UPDATE
    end

    alt AI Annotation Update
        WS->>Gemini: Minta Notulensi (Transkrip + Template Type)
        Gemini-->>WS: JSON Notulensi Terstruktur
        WS-->>User: ANNOTATION_UPDATE
    end

    alt Change Template / Export
        User->>WS: Ubah Template (misal: Formal MoM)
        WS->>Gemini: Re-generate Notulensi dengan Prompt MoM
        Gemini-->>WS: JSON Notulensi MoM
        WS-->>User: ANNOTATION_UPDATE
        User->>User: Klik Ekspor PDF / DOCX / MD
    end
```

---

## 4. Rencana Pengujian & Verifikasi

1. **Pengujian Backend Unit Tests**:
   - `pytest tests/test_annotator.py`: Memastikan `GeminiAnnotatorService` menghasilkan JSON valid untuk seluruh 4 template.
   - `pytest tests/test_meeting_router.py`: Memastikan endpoint upload & export merespon dengan benar.
2. **Pengujian Frontend**:
   - Memastikan build frontend (`npm run build`) berhasil tanpa error syntax/type.
   - Verifikasi interaksi UI: Upload file audio, pergantian template notulensi live, visualisasi waveform canvas, dan ekspor file PDF/DOCX/MD.
