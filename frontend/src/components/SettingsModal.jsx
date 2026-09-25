import React, { useEffect, useRef, useState } from 'react';
import { Settings, X, Key, Cpu, Globe } from 'lucide-react';

export default function SettingsModal({ isOpen, onClose, onSaveConfig }) {
  const dialogRef = useRef(null);

  const [deepgramKey, setDeepgramKey] = useState(localStorage.getItem('DEEPGRAM_API_KEY') || '');
  const [mode, setMode] = useState(localStorage.getItem('MODEL_MODE') || 'local');
  const [language, setLanguage] = useState(localStorage.getItem('PRIMARY_LANGUAGE') || 'id');

  useEffect(() => {
    if (isOpen) {
      dialogRef.current?.showModal();
      const apiUrl = (typeof window !== 'undefined' && window.location && window.location.hostname)
        ? `${window.location.protocol}//${window.location.hostname}:8000`
        : 'http://127.0.0.1:8000';
      
      fetch(`${apiUrl}/api/config`)
        .then(res => res.json())
        .then(data => {
          if (data.model_mode) {
            setMode(data.model_mode);
          }
          if (data.primary_language) {
            setLanguage(data.primary_language);
          }
        })
        .catch(err => console.warn('[SettingsModal] Failed to fetch backend config:', err));
    } else {
      dialogRef.current?.close();
    }
  }, [isOpen]);

  const handleSave = () => {
    localStorage.setItem('DEEPGRAM_API_KEY', deepgramKey);
    localStorage.setItem('MODEL_MODE', mode);
    localStorage.setItem('PRIMARY_LANGUAGE', language);

    onSaveConfig({
      deepgram_api_key: deepgramKey,
      mode,
      language
    });

    dialogRef.current?.close();
    onClose();
  };

  return (
    <dialog ref={dialogRef} onClose={onClose}>
      <div className="glass-panel" style={{ padding: '24px', borderRadius: 'var(--radius-lg)' }}>
        
        {/* Header */}
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: '20px' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: '10px' }}>
            <Settings size={20} color="var(--accent-primary)" />
            <h3 style={{ fontSize: '1.1rem', fontWeight: 600 }}>Pengaturan Model & API Keys</h3>
          </div>
          <button onClick={() => { dialogRef.current?.close(); onClose(); }} style={{ background: 'none', border: 'none', color: 'var(--text-muted)', cursor: 'pointer' }}>
            <X size={20} />
          </button>
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: '16px', marginBottom: '24px' }}>
          
          {/* Mode Selector */}
          <div>
            <label style={{ display: 'flex', alignItems: 'center', gap: '6px', fontSize: '0.85rem', fontWeight: 600, color: 'var(--text-secondary)', marginBottom: '6px' }}>
              <Cpu size={15} />
              <span>Mode Pemrosesan (Engine Mode):</span>
            </label>
            <select
              value={mode}
              onChange={(e) => setMode(e.target.value)}
              style={{
                width: '100%',
                background: 'rgba(0,0,0,0.3)',
                border: '1px solid var(--border-color)',
                color: 'white',
                padding: '10px 12px',
                borderRadius: 'var(--radius-md)',
                fontSize: '0.9rem'
              }}
            >
              <option value="cloud">Cloud API (Deepgram Streaming STT) — Rekomendasi Latensi Rendah</option>
              <option value="local">Local Mode (Faster-Whisper Local Engine)</option>
            </select>
          </div>

          {/* Primary Language */}
          <div>
            <label style={{ display: 'flex', alignItems: 'center', gap: '6px', fontSize: '0.85rem', fontWeight: 600, color: 'var(--text-secondary)', marginBottom: '6px' }}>
              <Globe size={15} />
              <span>Bahasa Utama Rapat:</span>
            </label>
            <select
              value={language}
              onChange={(e) => setLanguage(e.target.value)}
              style={{
                width: '100%',
                background: 'rgba(0,0,0,0.3)',
                border: '1px solid var(--border-color)',
                color: 'white',
                padding: '10px 12px',
                borderRadius: 'var(--radius-md)',
                fontSize: '0.9rem'
              }}
            >
              <option value="id">Bahasa Indonesia (Dukungan campuran/bilingual)</option>
              <option value="en">English (Bilingual)</option>
            </select>
          </div>

          {/* Deepgram API Key */}
          <div>
            <label style={{ display: 'flex', alignItems: 'center', gap: '6px', fontSize: '0.85rem', fontWeight: 600, color: 'var(--text-secondary)', marginBottom: '6px' }}>
              <Key size={15} />
              <span>Deepgram API Key (Live Diarization & STT):</span>
            </label>
            <input
              type="password"
              value={deepgramKey}
              onChange={(e) => setDeepgramKey(e.target.value)}
              placeholder="Masukkan API Key Deepgram Anda..."
              style={{
                width: '100%',
                background: 'rgba(0,0,0,0.3)',
                border: '1px solid var(--border-color)',
                color: 'white',
                padding: '10px 12px',
                borderRadius: 'var(--radius-md)',
                fontSize: '0.9rem'
              }}
            />
          </div>

        </div>

        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: '10px' }}>
          <button className="btn btn-secondary" onClick={() => { dialogRef.current?.close(); onClose(); }}>
            Batal
          </button>
          <button className="btn btn-primary" onClick={handleSave}>
            Simpan Pengaturan
          </button>
        </div>

      </div>
    </dialog>
  );
}
