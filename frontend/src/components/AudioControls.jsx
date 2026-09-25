import React, { useRef } from 'react';
import { Mic, MicOff, Monitor, Upload, Loader2, Radio } from 'lucide-react';
import AudioWaveform from './AudioWaveform';

export default function AudioControls({ 
  isRecording, 
  audioLevel = -100,
  formattedTime = '00:00',
  audioSource, 
  setAudioSource,
  audioDevices = [],
  selectedDeviceId = '',
  setSelectedDeviceId,
  onRefreshDevices,
  onStart, 
  onStop,
  onLoadDemo,
  onUploadFile,
  isUploading
}) {
  const fileInputRef = useRef(null);

  const handleFileChange = (e) => {
    const file = e.target.files && e.target.files[0];
    if (file && onUploadFile) {
      onUploadFile(file);
    }
  };

  return (
    <div className="glass-panel" style={{ padding: '16px 20px', marginBottom: '24px', display: 'flex', alignItems: 'center', justifyContent: 'space-between', flexWrap: 'wrap', gap: '16px' }}>
      
      {/* Audio Source Selector */}
      <div style={{ display: 'flex', alignItems: 'center', gap: '12px', flexWrap: 'wrap' }}>
        <span style={{ fontSize: '0.85rem', color: 'var(--text-secondary)', fontWeight: 500 }}>
          Sumber Audio:
        </span>
        <div style={{ display: 'flex', background: 'rgba(0,0,0,0.3)', padding: '4px', borderRadius: '10px', border: '1px solid var(--border-color)' }}>
          <button
            onClick={() => setAudioSource('mic')}
            disabled={isRecording || isUploading}
            style={{
              display: 'flex',
              alignItems: 'center',
              gap: '6px',
              padding: '6px 14px',
              borderRadius: '8px',
              border: 'none',
              fontSize: '0.85rem',
              fontWeight: 600,
              cursor: isRecording || isUploading ? 'not-allowed' : 'pointer',
              background: audioSource === 'mic' ? 'var(--accent-primary)' : 'transparent',
              color: audioSource === 'mic' ? 'white' : 'var(--text-secondary)',
              transition: 'all 0.2s ease'
            }}
          >
            <Mic size={15} />
            <span>Mikrofon</span>
          </button>
          <button
            onClick={() => setAudioSource('system')}
            disabled={isRecording || isUploading}
            style={{
              display: 'flex',
              alignItems: 'center',
              gap: '6px',
              padding: '6px 14px',
              borderRadius: '8px',
              border: 'none',
              fontSize: '0.85rem',
              fontWeight: 600,
              cursor: isRecording || isUploading ? 'not-allowed' : 'pointer',
              background: audioSource === 'system' ? 'var(--accent-primary)' : 'transparent',
              color: audioSource === 'system' ? 'white' : 'var(--text-secondary)',
              transition: 'all 0.2s ease'
            }}
          >
            <Monitor size={15} />
            <span>Suara Rapat / System Tab</span>
          </button>
        </div>

        {/* Microphone Device Dropdown Selector */}
        {audioSource === 'mic' && audioDevices.length > 0 && (
          <select
            value={selectedDeviceId}
            onChange={(e) => setSelectedDeviceId && setSelectedDeviceId(e.target.value)}
            onClick={() => onRefreshDevices && onRefreshDevices()}
            disabled={isRecording || isUploading}
            style={{
              background: 'rgba(20, 25, 40, 0.8)',
              color: 'var(--text-primary)',
              border: '1px solid var(--border-color)',
              borderRadius: '8px',
              padding: '6px 12px',
              fontSize: '0.82rem',
              fontWeight: 500,
              maxWidth: '220px',
              outline: 'none',
              cursor: isRecording || isUploading ? 'not-allowed' : 'pointer'
            }}
            title="Pilih Perangkat Mikrofon"
          >
            {audioDevices.map((dev, idx) => {
              const label = dev.label || `Mikrofon ${idx + 1}`;
              const lblLower = label.toLowerCase();
              const isMac = (lblLower.includes('macbook') || lblLower.includes('mac') || lblLower.includes('built-in')) && !lblLower.includes('iphone');
              return (
                <option key={dev.deviceId || idx} value={dev.deviceId}>
                  {isMac ? `💻 ${label}` : lblLower.includes('iphone') ? `📱 ${label}` : `🎙️ ${label}`}
                </option>
              );
            })}
          </select>
        )}
      </div>

      {/* Audio Recorder Visualizer & Controls */}
      <div style={{ display: 'flex', alignItems: 'center', gap: '16px', flexWrap: 'wrap' }}>
        
        {/* Dynamic Sound Wave & Timer Bar (Active during recording or stand-by preview) */}
        <div style={{ 
          display: 'flex', 
          alignItems: 'center', 
          gap: '12px', 
          background: 'rgba(15, 23, 42, 0.8)', 
          padding: '6px 16px', 
          borderRadius: '12px', 
          border: isRecording ? '1px solid rgba(99, 102, 241, 0.4)' : '1px solid var(--border-color)',
          boxShadow: isRecording ? '0 0 12px rgba(99, 102, 241, 0.2)' : 'none',
          transition: 'all 0.3s ease'
        }}>
          {isRecording && (
            <div style={{ display: 'flex', alignItems: 'center', gap: '6px' }}>
              <span className="recording-pulse" style={{ width: '8px', height: '8px', borderRadius: '50%', backgroundColor: '#f43f5e' }} />
              <span style={{ fontSize: '0.75rem', fontWeight: 700, color: '#f43f5e', letterSpacing: '0.5px' }}>REC</span>
            </div>
          )}

          {/* Sound Wave Equalizer Bars */}
          <AudioWaveform 
            audioLevel={audioLevel} 
            isRecording={isRecording} 
            variant="bars" 
            barCount={28} 
            width={180} 
            height={32} 
          />

          {/* Recording Duration Timer */}
          <div style={{ 
            fontSize: '0.9rem', 
            fontWeight: 700, 
            fontFamily: 'monospace', 
            color: isRecording ? '#a5b4fc' : 'var(--text-secondary)',
            minWidth: '45px',
            textAlign: 'right'
          }}>
            {formattedTime}
          </div>
        </div>

        {/* Main Controls & File Upload */}
        <div style={{ display: 'flex', alignItems: 'center', gap: '12px' }}>
          {!isRecording ? (
            <button 
              className="btn btn-primary"
              onClick={onStart}
              disabled={isUploading}
              style={{ padding: '12px 24px', fontSize: '0.9rem' }}
            >
              <Mic size={18} />
              <span>Mulai Catat Rapat (Live)</span>
            </button>
          ) : (
            <button 
              className="btn btn-danger"
              onClick={onStop}
              style={{ padding: '12px 24px', fontSize: '0.9rem' }}
            >
              <MicOff size={18} />
              <span>Hentikan Pencatatan</span>
            </button>
          )}

          {/* Audio File Upload Button */}
          <input 
            type="file"
            ref={fileInputRef}
            onChange={handleFileChange}
            accept="audio/*,.mp3,.wav,.m4a,.ogg,.webm"
            style={{ display: 'none' }}
          />

          <button
            className="btn btn-secondary"
            onClick={() => fileInputRef.current && fileInputRef.current.click()}
            disabled={isRecording || isUploading}
            title="Upload file rekaman rapat (.mp3, .wav, .m4a)"
            style={{ padding: '12px 18px', fontSize: '0.9rem' }}
          >
            {isUploading ? (
              <>
                <Loader2 size={16} className="animate-spin" />
                <span>Memproses File...</span>
              </>
            ) : (
              <>
                <Upload size={16} />
                <span>Upload Audio</span>
              </>
            )}
          </button>
        </div>

      </div>

    </div>
  );
}
