import React, { useEffect, useRef } from 'react';
import { Users, X, UserCheck } from 'lucide-react';

export default function SpeakerManager({ isOpen, onClose, speakerMap, onRenameSpeaker }) {
  const dialogRef = useRef(null);

  useEffect(() => {
    if (isOpen) {
      dialogRef.current?.showModal();
    } else {
      dialogRef.current?.close();
    }
  }, [isOpen]);

  const handleClose = () => {
    dialogRef.current?.close();
    onClose();
  };

  const speakersList = Object.keys(speakerMap).length > 0 
    ? Object.entries(speakerMap) 
    : [['Speaker 0', 'Speaker 0'], ['Speaker 1', 'Speaker 1']];

  return (
    <dialog ref={dialogRef} onClose={onClose}>
      <div className="glass-panel" style={{ padding: '24px', borderRadius: 'var(--radius-lg)' }}>
        
        {/* Header */}
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: '20px' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: '10px' }}>
            <Users size={20} color="var(--accent-primary)" />
            <h3 style={{ fontSize: '1.1rem', fontWeight: 600 }}>Kelola Pembicara Rapat</h3>
          </div>
          <button 
            onClick={handleClose} 
            style={{ background: 'none', border: 'none', color: 'var(--text-muted)', cursor: 'pointer' }}
          >
            <X size={20} />
          </button>
        </div>

        <p style={{ fontSize: '0.85rem', color: 'var(--text-secondary)', marginBottom: '16px' }}>
          Sistem otomatis membedakan tiap pembicara (diarization). Anda dapat memberikan nama asli untuk tiap pembicara di bawah ini:
        </p>

        {/* Speakers List */}
        <div style={{ display: 'flex', flexDirection: 'column', gap: '12px', marginBottom: '20px' }}>
          {speakersList.map(([rawName, customName]) => (
            <div 
              key={rawName}
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                background: 'rgba(255,255,255,0.04)',
                border: '1px solid var(--border-color)',
                borderRadius: 'var(--radius-md)',
                padding: '10px 14px'
              }}
            >
              <span style={{ fontSize: '0.9rem', fontWeight: 600, color: 'var(--accent-purple)' }}>
                {rawName}
              </span>

              <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
                <input
                  type="text"
                  defaultValue={customName}
                  placeholder="Nama Pembicara (mis: Budi)"
                  onBlur={(e) => {
                    const val = e.target.value.trim();
                    if (val && val !== customName) {
                      onRenameSpeaker(rawName, val);
                    }
                  }}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      const val = e.target.value.trim();
                      if (val && val !== customName) {
                        onRenameSpeaker(rawName, val);
                      }
                    }
                  }}
                  style={{
                    background: 'rgba(0,0,0,0.3)',
                    border: '1px solid var(--border-color)',
                    color: 'white',
                    padding: '6px 12px',
                    borderRadius: 'var(--radius-sm)',
                    fontSize: '0.85rem'
                  }}
                />
              </div>
            </div>
          ))}
        </div>

        <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
          <button className="btn btn-primary" onClick={handleClose}>
            Selesai
          </button>
        </div>

      </div>
    </dialog>
  );
}
