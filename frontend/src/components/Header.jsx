import React, { useState } from 'react';
import { Sparkles, Settings, Download, Users, Columns, MessageSquare, BookOpen } from 'lucide-react';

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
  const [showExportMenu, setShowExportMenu] = useState(false);

  return (
    <header className="glass-panel" style={{ padding: '16px 24px', marginBottom: '24px' }}>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', flexWrap: 'wrap', gap: '16px' }}>
        
        {/* Brand & App Name */}
        <div style={{ display: 'flex', alignItems: 'center', gap: '12px' }}>
          <div style={{
            width: '42px',
            height: '42px',
            borderRadius: '12px',
            background: 'linear-gradient(135deg, #6366f1, #8b5cf6)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            boxShadow: '0 4px 12px rgba(99, 102, 241, 0.4)'
          }}>
            <Sparkles size={22} color="#ffffff" />
          </div>
          <div>
            <h1 style={{ fontSize: '1.3rem', fontWeight: 700, background: 'linear-gradient(90deg, #ffffff, #a5b4fc)', WebkitBackgroundClip: 'text', WebkitTextFillColor: 'transparent' }}>
              Live Meeting Transcriber
            </h1>
            <p style={{ fontSize: '0.8rem', color: 'var(--text-secondary)' }}>
              Real-time Transkripsi & Neural Speaker Diarization
            </p>
          </div>
        </div>

        {/* Connection Status Badge */}
        <div style={{ display: 'flex', alignItems: 'center', gap: '8px', background: 'rgba(0, 0, 0, 0.2)', padding: '6px 14px', borderRadius: '20px', border: '1px solid var(--border-color)' }}>
          <span className={isRecording ? 'recording-pulse' : ''} style={{
            width: '10px',
            height: '10px',
            borderRadius: '50%',
            backgroundColor: isRecording ? 'var(--accent-rose)' : 'var(--text-muted)'
          }} />
          <span style={{ fontSize: '0.85rem', fontWeight: 500, color: 'var(--text-secondary)' }}>
            {connectionStatus}
          </span>
        </div>

        {/* Action Controls */}
        <div style={{ display: 'flex', alignItems: 'center', gap: '10px', position: 'relative' }}>
          <button 
            className="btn btn-secondary"
            onClick={onOpenSpeakerManager}
            title="Kelola Pembicara Rapat"
          >
            <Users size={16} />
            <span>Pembicara ({speakerCount})</span>
          </button>

          {/* Export Multi-Format Dropdown */}
          <div style={{ position: 'relative' }}>
            <button 
              className="btn btn-primary"
              onClick={() => setShowExportMenu(!showExportMenu)}
              title="Export Catatan Rapat"
            >
              <Download size={16} />
              <span>Export</span>
            </button>

            {showExportMenu && (
              <div 
                style={{
                  position: 'absolute',
                  top: '110%',
                  right: 0,
                  background: '#1e293b',
                  border: '1px solid var(--border-color)',
                  borderRadius: '8px',
                  boxShadow: '0 10px 20px rgba(0,0,0,0.5)',
                  padding: '6px',
                  display: 'flex',
                  flexDirection: 'column',
                  gap: '4px',
                  zIndex: 100,
                  minWidth: '150px'
                }}
                onMouseLeave={() => setShowExportMenu(false)}
              >
                <button
                  onClick={() => { onExportPdf && onExportPdf(); setShowExportMenu(false); }}
                  className="btn btn-secondary"
                  style={{ justifyContent: 'flex-start', fontSize: '0.8rem', padding: '6px 10px' }}
                >
                  📄 Export PDF
                </button>
                <button
                  onClick={() => { onExportDocx && onExportDocx(); setShowExportMenu(false); }}
                  className="btn btn-secondary"
                  style={{ justifyContent: 'flex-start', fontSize: '0.8rem', padding: '6px 10px' }}
                >
                  📝 Export Word (.docx)
                </button>
                <button
                  onClick={() => { onExportMarkdown && onExportMarkdown(); setShowExportMenu(false); }}
                  className="btn btn-secondary"
                  style={{ justifyContent: 'flex-start', fontSize: '0.8rem', padding: '6px 10px' }}
                >
                  📌 Export Markdown (.md)
                </button>
                <button
                  onClick={() => { onExportJson && onExportJson(); setShowExportMenu(false); }}
                  className="btn btn-secondary"
                  style={{ justifyContent: 'flex-start', fontSize: '0.8rem', padding: '6px 10px' }}
                >
                  📊 Export JSON
                </button>
              </div>
            )}
          </div>

          <button 
            className="btn btn-secondary"
            onClick={onOpenSettings}
            title="Pengaturan Model & API Keys"
          >
            <Settings size={16} />
          </button>
        </div>

      </div>
    </header>
  );
}
