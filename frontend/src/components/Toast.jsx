import React from 'react';

export default function Toast({ toast, onClose }) {
  if (!toast) return null;

  const typeStyles = {
    info: { border: '#3b82f6', icon: 'ℹ️' },
    success: { border: '#10b981', icon: '✅' },
    warning: { border: '#f59e0b', icon: '⚠️' },
    error: { border: '#ef4444', icon: '🚨' }
  };

  const style = typeStyles[toast.type] || typeStyles.info;

  return (
    <div style={{
      position: 'fixed',
      bottom: '24px',
      right: '24px',
      background: '#1e293b',
      borderLeft: `4px solid ${style.border}`,
      color: '#f8fafc',
      padding: '14px 20px',
      borderRadius: '10px',
      boxShadow: '0 20px 25px -5px rgba(0, 0, 0, 0.4), 0 8px 10px -6px rgba(0, 0, 0, 0.3)',
      zIndex: 9999,
      display: 'flex',
      alignItems: 'center',
      gap: '12px',
      fontWeight: 500,
      fontSize: '14px',
      maxWidth: '420px',
      animation: 'slideIn 0.3s ease-out forwards'
    }}>
      <span>{style.icon}</span>
      <span style={{ flex: 1 }}>{toast.message}</span>
      {onClose && (
        <button
          onClick={onClose}
          style={{
            background: 'none',
            border: 'none',
            color: '#94a3b8',
            cursor: 'pointer',
            fontSize: '16px',
            padding: '0 4px'
          }}
        >
          ×
        </button>
      )}
    </div>
  );
}
