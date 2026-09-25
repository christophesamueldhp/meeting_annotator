export const sampleDemoTranscript = [
  {
    id: 1,
    speaker_raw: 'Speaker 0',
    speaker: 'Budi (PM)',
    transcript: 'Halo semuanya, selamat sore. Mari kita mulai rapat mingguan untuk project Meeting Annotator ini.',
    is_final: true,
    timestamp: Date.now() / 1000 - 120
  },
  {
    id: 2,
    speaker_raw: 'Speaker 1',
    speaker: 'Siti (AI Lead)',
    transcript: 'Sore Mas Budi. Untuk progress AI, kita sudah berhasil mengintegrasikan Deepgram Nova-3 untuk real-time speaker diarization dan Gemini 2.0 Flash untuk live meeting notes.',
    is_final: true,
    timestamp: Date.now() / 1000 - 90
  },
  {
    id: 3,
    speaker_raw: 'Speaker 2',
    speaker: 'Andi (Frontend Dev)',
    transcript: 'Awesome! From the frontend side, the React UI uses AudioWorklet for 16kHz PCM downsampling without any main thread UI lag. Glassmorphic theme is also completed.',
    is_final: true,
    timestamp: Date.now() / 1000 - 60
  },
  {
    id: 4,
    speaker_raw: 'Speaker 0',
    speaker: 'Budi (PM)',
    transcript: 'Bagus sekali. Mas Andi, tolong siapkan dokumentasi API dan fitur export PDF/Markdown ya, targetnya selesai besok sore.',
    is_final: true,
    timestamp: Date.now() / 1000 - 30
  },
  {
    id: 5,
    speaker_raw: 'Speaker 1',
    speaker: 'Siti (AI Lead)',
    transcript: 'Saya juga akan menambahkan benchmark tes akurasi bahasa Indonesia dan English code-switching sebelum deployment.',
    is_final: true,
    timestamp: Date.now() / 1000 - 10
  }
];

export const sampleDemoAnnotations = {
  executive_summary: 'Rapat mingguan membahas kemajuan proyek Meeting Annotator AI. Fitur real-time diarization, Gemini AI live notes, dan UI AudioWorklet berkinerja tinggi telah berhasil diintegrasikan dengan baik.',
  action_items: [
    {
      task: 'Menyiapkan dokumentasi API dan memperbarui fitur export PDF/Markdown',
      assignee: 'Andi (Frontend Dev)',
      deadline: 'Besok Sore',
      status: 'Pending'
    },
    {
      task: 'Melakukan benchmark tes akurasi transkrip Bahasa Indonesia & English code-switching',
      assignee: 'Siti (AI Lead)',
      deadline: 'Minggu Ini',
      status: 'Pending'
    }
  ],
  key_decisions: [
    'Deepgram Nova-3 dan Gemini 2.0 Flash disepakati sebagai cloud engine utama.',
    'UI menggunakan AudioWorklet untuk memastikan keandalan streaming audio 16kHz PCM.'
  ],
  discussion_topics: [
    {
      topic: 'Progress Integrasi AI & Diarization',
      summary: 'Diarization real-time dan notulen otomatis Gemini telah terhubung.'
    },
    {
      topic: 'Optimasi Frontend Web Audio',
      summary: 'Penggunaan AudioWorklet menjaga animasi 60fps tanpa UI lag.'
    }
  ],
  sentiment: 'Sangat Produktif'
};
