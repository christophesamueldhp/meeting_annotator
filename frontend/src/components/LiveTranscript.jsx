import React, { useState, useEffect, useRef } from 'react';
import { MessageSquare, UserCheck, Clock, Search, Copy, Check } from 'lucide-react';

export default function LiveTranscript({ segments, interimSegment, onRenameSpeaker }) {
  const bottomRef = useRef(null);
  const [searchQuery, setSearchQuery] = useState('');
  const [copiedIdx, setCopiedIdx] = useState(null);

  // Auto-scroll to bottom on new transcript segments or interim updates if user is not searching
  useEffect(() => {
    if (!searchQuery) {
      bottomRef.current?.scrollIntoView({ behavior: 'smooth' });
    }
  }, [segments, interimSegment, searchQuery]);

  const getSpeakerBadgeClass = (speakerRaw) => {
    // Extract speaker ID integer if available
    const match = (speakerRaw || '').match(/\d+/);
    const id = match ? parseInt(match[0], 10) % 6 : 0;
    return `speaker-badge speaker-badge-${id}`;
  };

  const formatTimestamp = (ts) => {
    if (!ts) return '';
    const date = new Date(ts * 1000);
    return date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
  };

  const handleCopySegment = (text, idx) => {
    navigator.clipboard.writeText(text);
    setCopiedIdx(idx);
    setTimeout(() => setCopiedIdx(null), 2000);
  };

  const filteredSegments = segments.filter((seg) => {
    if (!searchQuery.trim()) return true;
    const query = searchQuery.toLowerCase();
    const transcriptMatch = (seg.transcript || '').toLowerCase().includes(query);
    const speakerMatch = (seg.speaker || seg.speaker_raw || '').toLowerCase().includes(query);
    return transcriptMatch || speakerMatch;
  });

  return (
    <div className="glass-panel" style={{ height: 'calc(100vh - 240px)', display: 'flex', flexDirection: 'column' }}>
      
      {/* Panel Header with Search Bar */}
      <div style={{ padding: '14px 20px', borderBottom: '1px solid var(--border-color)', display: 'flex', alignItems: 'center', justifyContent: 'space-between', flexWrap: 'wrap', gap: '10px' }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
          <MessageSquare size={18} color="var(--accent-primary)" />
          <h2 style={{ fontSize: '1rem', fontWeight: 600 }}>Transkrip Rapat Live</h2>
          <span style={{ fontSize: '0.75rem', color: 'var(--text-muted)', background: 'rgba(255,255,255,0.05)', padding: '2px 8px', borderRadius: '10px' }}>
            {segments.length} segmen
          </span>
        </div>

        {/* Live Search Input */}
        <div className="search-input-container">
          <Search size={14} color="var(--text-muted)" style={{ position: 'absolute', left: '10px', pointerEvents: 'none' }} />
          <input
            type="text"
            placeholder="Cari transkrip..."
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            className="search-input"
          />
        </div>
      </div>

      {/* Transcript Scroll Area */}
      <div style={{ flex: 1, overflowY: 'auto', padding: '20px', display: 'flex', flexDirection: 'column', gap: '14px' }}>
        {filteredSegments.length === 0 ? (
          <div style={{ textAlign: 'center', margin: 'auto', color: 'var(--text-muted)', padding: '40px 20px' }}>
            <MessageSquare size={44} style={{ opacity: 0.3, marginBottom: '12px' }} />
            <p style={{ fontWeight: 500 }}>
              {searchQuery ? `Tidak ada segmen cocok dengan "${searchQuery}"` : 'Belum ada transkrip.'}
            </p>
            <p style={{ fontSize: '0.85rem', marginTop: '4px' }}>
              {searchQuery ? 'Coba kata kunci lain.' : 'Klik "Mulai Catat Rapat" untuk merekam pembicaraan secara langsung.'}
            </p>
          </div>
        ) : (
          filteredSegments.map((seg, idx) => (
            <div 
              key={seg.id || idx}
              style={{
                background: 'rgba(255,255,255,0.03)',
                border: '1px solid var(--border-color)',
                borderRadius: 'var(--radius-md)',
                padding: '14px 18px',
                transition: 'all 0.2s ease'
              }}
            >
              {/* Speaker Header */}
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: '8px' }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
                  <span className={getSpeakerBadgeClass(seg.speaker_raw)}>
                    {seg.speaker || 'Speaker 0'}
                  </span>
                  <button
                    onClick={() => {
                      const newName = prompt(`Ubah nama untuk ${seg.speaker || seg.speaker_raw}:`, seg.speaker);
                      if (newName && newName.trim()) {
                        onRenameSpeaker(seg.speaker_raw || 'Speaker 0', newName.trim());
                      }
                    }}
                    title="Ubah nama pembicara ini"
                    style={{
                      background: 'none',
                      border: 'none',
                      color: 'var(--text-muted)',
                      cursor: 'pointer',
                      fontSize: '0.75rem',
                      display: 'flex',
                      alignItems: 'center',
                      gap: '4px'
                    }}
                  >
                    <UserCheck size={12} />
                    <span>Ubah nama</span>
                  </button>
                </div>

                <div style={{ display: 'flex', alignItems: 'center', gap: '8px', fontSize: '0.75rem', color: 'var(--text-muted)' }}>
                  <button
                    onClick={() => handleCopySegment(seg.transcript, idx)}
                    title="Salin teks segmen ini"
                    style={{
                      background: 'none',
                      border: 'none',
                      color: copiedIdx === idx ? 'var(--accent-secondary)' : 'var(--text-muted)',
                      cursor: 'pointer',
                      display: 'flex',
                      alignItems: 'center',
                      gap: '3px',
                      fontSize: '0.75rem'
                    }}
                  >
                    {copiedIdx === idx ? <Check size={12} /> : <Copy size={12} />}
                    <span>{copiedIdx === idx ? 'Tersalin' : 'Salin'}</span>
                  </button>
                  <div style={{ display: 'flex', alignItems: 'center', gap: '4px' }}>
                    <Clock size={12} />
                    <span>{formatTimestamp(seg.timestamp)}</span>
                  </div>
                </div>
              </div>

              {/* Speech Content */}
              <p style={{ fontSize: '0.95rem', lineHeight: '1.5', color: seg.is_final ? 'var(--text-primary)' : 'var(--text-secondary)' }}>
                {seg.transcript}
              </p>
            </div>
          ))
        )}

        {/* Live Interim Hypothesis Preview Box */}
        {interimSegment && interimSegment.transcript && (
          <div 
            style={{
              background: 'rgba(99, 102, 241, 0.08)',
              border: '1px dashed var(--accent-primary)',
              borderRadius: 'var(--radius-md)',
              padding: '14px 18px',
              opacity: 0.9,
              transition: 'all 0.15s ease-in-out'
            }}
          >
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: '6px' }}>
              <span className={getSpeakerBadgeClass(interimSegment.speaker_raw)}>
                {interimSegment.speaker || 'Speaker 0'}
              </span>
              <span style={{ fontSize: '0.7rem', color: 'var(--accent-primary)', fontWeight: 500, letterSpacing: '0.5px' }}>
                🎙️ Transkripsi Live...
              </span>
            </div>
            <p style={{ fontSize: '0.95rem', lineHeight: '1.5', color: 'var(--text-secondary)', fontStyle: 'italic' }}>
              {interimSegment.transcript}
            </p>
          </div>
        )}

        <div ref={bottomRef} />
      </div>

    </div>
  );
}

