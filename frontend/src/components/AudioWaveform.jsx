import React, { useEffect, useRef } from 'react';

export default function AudioWaveform({ 
  audioLevel = -100, 
  isRecording = false, 
  variant = 'bars', // 'bars' | 'wave'
  barCount = 32,
  width = 200,
  height = 36
}) {
  const canvasRef = useRef(null);
  const animFrameRef = useRef(null);
  const barHeightsRef = useRef(new Array(barCount).fill(4));

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    let phase = 0;

    const render = () => {
      const w = canvas.width;
      const h = canvas.height;
      ctx.clearRect(0, 0, w, h);

      // Normalize level from dB (-80 to 0) or raw (0 to 1)
      let rawLevel = 0;
      if (isRecording) {
        if (typeof audioLevel === 'number' && audioLevel > -100) {
          rawLevel = Math.max(0.15, (audioLevel + 80) / 80);
        } else {
          rawLevel = 0.35;
        }
      } else {
        rawLevel = 0.04;
      }
      const normLevel = Math.min(1.0, Math.max(0.04, rawLevel));

      if (variant === 'bars') {
        const gap = 3;
        const totalGap = gap * (barCount - 1);
        const barWidth = Math.max(2, (w - totalGap) / barCount);

        const targetHeights = [];
        const middle = barCount / 2;

        for (let i = 0; i < barCount; i++) {
          const distFromCenter = Math.abs(i - middle) / middle;
          const centerWeight = Math.cos(distFromCenter * (Math.PI / 2.2));
          
          let voiceJitter = 0;
          if (isRecording) {
            voiceJitter = Math.sin(phase * 4 + i * 0.6) * 0.3 + Math.cos(phase * 7 + i * 1.3) * 0.25;
          } else {
            voiceJitter = Math.sin(phase + i * 0.3) * 0.05;
          }

          const hRatio = Math.max(0.08, normLevel * centerWeight + voiceJitter * normLevel);
          const barH = Math.min(h - 4, Math.max(4, h * hRatio));
          targetHeights.push(barH);
        }

        // Smooth height transitions
        for (let i = 0; i < barCount; i++) {
          const current = barHeightsRef.current[i] || 4;
          const target = targetHeights[i];
          barHeightsRef.current[i] = current + (target - current) * 0.3;
        }

        // Gradient for audio recorder visualizer bars
        const gradient = ctx.createLinearGradient(0, 0, w, 0);
        if (isRecording) {
          gradient.addColorStop(0, '#6366f1');
          gradient.addColorStop(0.5, '#a855f7');
          gradient.addColorStop(1, '#f43f5e');
        } else {
          gradient.addColorStop(0, '#334155');
          gradient.addColorStop(1, '#475569');
        }

        ctx.fillStyle = gradient;

        for (let i = 0; i < barCount; i++) {
          const barH = barHeightsRef.current[i];
          const x = i * (barWidth + gap);
          const y = (h - barH) / 2;

          ctx.beginPath();
          if (typeof ctx.roundRect === 'function') {
            ctx.roundRect(x, y, barWidth, barH, Math.min(barWidth / 2, barH / 2));
          } else {
            ctx.rect(x, y, barWidth, barH);
          }
          ctx.fill();
        }

      } else {
        // Continuous wave variant
        ctx.beginPath();
        ctx.lineWidth = 3;
        ctx.strokeStyle = isRecording ? '#6366f1' : '#64748b';

        for (let x = 0; x < w; x++) {
          const angle = (x / w) * Math.PI * 4 + phase;
          const amp = (h / 2.5) * normLevel;
          const y = h / 2 + Math.sin(angle) * amp;
          if (x === 0) ctx.moveTo(x, y);
          else ctx.lineTo(x, y);
        }
        ctx.stroke();
      }

      phase += isRecording ? 0.14 : 0.03;
      animFrameRef.current = requestAnimationFrame(render);
    };

    render();
    return () => {
      if (animFrameRef.current) cancelAnimationFrame(animFrameRef.current);
    };
  }, [audioLevel, isRecording, variant, barCount]);

  return (
    <canvas
      ref={canvasRef}
      width={width}
      height={height}
      style={{
        display: 'block',
        borderRadius: '8px',
        background: 'rgba(15, 23, 42, 0.7)',
        border: '1px solid rgba(255, 255, 255, 0.08)',
        boxShadow: isRecording ? '0 0 16px rgba(99, 102, 241, 0.25)' : 'none',
        transition: 'all 0.3s ease'
      }}
    />
  );
}
