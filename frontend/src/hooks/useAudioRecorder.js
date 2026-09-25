import { useState, useRef, useCallback, useEffect } from 'react';

const getDynamicHost = () => {
  if (typeof window !== 'undefined' && window.location && window.location.hostname) {
    return window.location.hostname;
  }
  return '127.0.0.1';
};

const getWsBaseUrl = () => {
  if (typeof import.meta !== 'undefined' && import.meta.env && import.meta.env.VITE_WS_URL) {
    return import.meta.env.VITE_WS_URL;
  }
  const host = getDynamicHost();
  const protocol = typeof window !== 'undefined' && window.location && window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${protocol}//${host}:8000`;
};

const getApiBaseUrl = () => {
  if (typeof import.meta !== 'undefined' && import.meta.env && import.meta.env.VITE_API_URL) {
    return import.meta.env.VITE_API_URL;
  }
  const host = getDynamicHost();
  const protocol = typeof window !== 'undefined' && window.location && window.location.protocol ? window.location.protocol : 'http:';
  return `${protocol}//${host}:8000`;
};

const WS_BASE_URL = getWsBaseUrl();
const API_BASE_URL = getApiBaseUrl();

export function useAudioRecorder(onTranscriptUpdate, onAnnotationUpdate, onAudioLevel, showToast) {
  const [isRecording, setIsRecording] = useState(false);
  const [isConnected, setIsConnected] = useState(false);
  const [isUploading, setIsUploading] = useState(false);
  const [audioSource, setAudioSource] = useState('mic');
  const [connectionStatus, setConnectionStatus] = useState('Disconnected');
  const [audioDevices, setAudioDevices] = useState([]);
  const [selectedDeviceId, setSelectedDeviceId] = useState('');
  const [recordingTime, setRecordingTime] = useState(0);

  const wsRef = useRef(null);
  const audioContextRef = useRef(null);
  const workletNodeRef = useRef(null);
  const mediaStreamRef = useRef(null);
  const analyserRef = useRef(null);
  const animFrameRef = useRef(null);
  const timerRef = useRef(null);
  const reconnectAttemptsRef = useRef(0);

  const refreshAudioDevices = useCallback(async () => {
    try {
      if (!navigator.mediaDevices || !navigator.mediaDevices.enumerateDevices) return;
      const devices = await navigator.mediaDevices.enumerateDevices();
      const inputs = devices.filter(d => d.kind === 'audioinput');
      setAudioDevices(inputs);

      setSelectedDeviceId(prev => {
        if (prev && inputs.some(d => d.deviceId === prev)) return prev;
        const macMic = inputs.find(d => {
          const lbl = d.label.toLowerCase();
          return (lbl.includes('macbook') || lbl.includes('mac') || lbl.includes('built-in') || lbl.includes('internal')) && !lbl.includes('iphone');
        });
        return macMic ? macMic.deviceId : (inputs[0]?.deviceId || '');
      });
    } catch (err) {
      console.warn('[AudioRecorder] Cannot enumerate audio devices:', err);
    }
  }, []);

  useEffect(() => {
    refreshAudioDevices();
    if (navigator.mediaDevices && navigator.mediaDevices.addEventListener) {
      navigator.mediaDevices.addEventListener('devicechange', refreshAudioDevices);
      return () => navigator.mediaDevices.removeEventListener('devicechange', refreshAudioDevices);
    }
  }, [refreshAudioDevices]);

  const connectWebSocket = useCallback(() => {
    const wsUrl = `${WS_BASE_URL}/ws/meeting`;
    setConnectionStatus('Connecting...');
    
    const ws = new WebSocket(wsUrl);
    wsRef.current = ws;

    ws.onopen = () => {
      setIsConnected(true);
      setConnectionStatus('Connected');
      reconnectAttemptsRef.current = 0;
      if (showToast) showToast('Terhubung ke Backend Live Annotator', 'success', 2500);

      ws.pingInterval = setInterval(() => {
        if (ws.readyState === WebSocket.OPEN) {
          ws.send(JSON.stringify({ type: 'PING' }));
        }
      }, 15000);
    };

    ws.onmessage = (event) => {
      try {
        const payload = JSON.parse(event.data);
        const { type, data } = payload;

        if (type === 'TRANSCRIPT_UPDATE') {
          if (onTranscriptUpdate) onTranscriptUpdate(data.segment, data.all_segments, data.interim_segment);
        } else if (type === 'ANNOTATION_UPDATE') {
          if (onAnnotationUpdate) onAnnotationUpdate(data);
        } else if (type === 'AUDIO_LEVEL') {
          if (onAudioLevel) onAudioLevel(data.db);
        } else if (type === 'SPEAKER_MAPPING_UPDATED') {
          if (onTranscriptUpdate) onTranscriptUpdate(null, data.all_segments);
        } else if (type === 'TEMPLATE_UPDATED') {
          if (showToast) showToast(`Template Notulensi diperbarui: ${data.template}`, 'info', 2000);
        }
      } catch (err) {
        console.error('[WebSocket] Parse error:', err);
      }
    };

    ws.onclose = () => {
      setIsConnected(false);
      setConnectionStatus('Disconnected');
      if (ws.pingInterval) clearInterval(ws.pingInterval);

      // Auto-reconnect up to 5 attempts if recording
      if (reconnectAttemptsRef.current < 5) {
        reconnectAttemptsRef.current += 1;
        const delay = Math.min(5000, 1000 * Math.pow(2, reconnectAttemptsRef.current));
        setConnectionStatus(`Reconnect (${reconnectAttemptsRef.current}/5)...`);
        setTimeout(() => {
          connectWebSocket();
        }, delay);
      } else if (showToast) {
        showToast('Koneksi terputus. Silakan pastikan server backend berjalan.', 'error', 5000);
      }
    };

    ws.onerror = (err) => {
      console.error('[WebSocket] Error:', err);
      setConnectionStatus('Connection Error');
    };

    return ws;
  }, [onTranscriptUpdate, onAnnotationUpdate, onAudioLevel, showToast]);

  const startRecording = async () => {
    try {
      setConnectionStatus('Connecting...');
      
      let ws = wsRef.current;
      if (!ws || ws.readyState !== WebSocket.OPEN) {
        ws = connectWebSocket();
        
        let attempts = 0;
        await new Promise((resolve, reject) => {
          const checkReady = setInterval(() => {
            attempts++;
            if (ws.readyState === WebSocket.OPEN) {
              clearInterval(checkReady);
              resolve();
            } else if (ws.readyState === WebSocket.CLOSED || ws.readyState === WebSocket.CLOSING || attempts > 150) {
              clearInterval(checkReady);
              reject(new Error("Tidak dapat terhubung ke Backend Server (port 8000). Pastikan backend running."));
            }
          }, 100);
        });
      }

      let stream;
      if (audioSource === 'system') {
        stream = await navigator.mediaDevices.getDisplayMedia({
          video: true,
          audio: { echoCancellation: true, noiseSuppression: true, sampleRate: 16000 }
        });
      } else {
        const audioConstraints = {
          channelCount: 1,
          sampleRate: 16000,
          echoCancellation: true,
          noiseSuppression: true
        };
        if (selectedDeviceId) {
          audioConstraints.deviceId = { exact: selectedDeviceId };
        }
        try {
          stream = await navigator.mediaDevices.getUserMedia({ audio: audioConstraints });
        } catch (e) {
          console.warn('[AudioRecorder] Fallback getUserMedia without exact deviceId:', e);
          stream = await navigator.mediaDevices.getUserMedia({
            audio: { channelCount: 1, sampleRate: 16000, echoCancellation: true, noiseSuppression: true }
          });
        }
        refreshAudioDevices();
      }
      mediaStreamRef.current = stream;

      const audioCtx = new (window.AudioContext || window.webkitAudioContext)({ sampleRate: 16000 });
      audioContextRef.current = audioCtx;

      if (audioCtx.state === 'suspended') {
        await audioCtx.resume();
      }

      await audioCtx.audioWorklet.addModule('/audio-processor.js');
      const workletNode = new AudioWorkletNode(audioCtx, 'audio-processor');
      workletNodeRef.current = workletNode;

      const sourceNode = audioCtx.createMediaStreamSource(stream);
      
      // Setup AnalyserNode for live visualizer audio level sampling
      const analyser = audioCtx.createAnalyser();
      analyser.fftSize = 64;
      analyser.smoothingTimeConstant = 0.8;
      sourceNode.connect(analyser);
      analyserRef.current = analyser;

      sourceNode.connect(workletNode);
      workletNode.connect(audioCtx.destination);

      const dataArray = new Uint8Array(analyser.frequencyBinCount);
      const updateAudioLevel = () => {
        if (analyserRef.current) {
          analyserRef.current.getByteFrequencyData(dataArray);
          let sum = 0;
          for (let i = 0; i < dataArray.length; i++) {
            sum += dataArray[i];
          }
          const avg = sum / dataArray.length;
          // Scale avg (0-255) to dB range (-80 to 0)
          const db = Math.min(0, Math.max(-80, (avg / 255) * 80 - 80));
          if (onAudioLevel) onAudioLevel(db);
          animFrameRef.current = requestAnimationFrame(updateAudioLevel);
        }
      };
      updateAudioLevel();

      workletNode.port.onmessage = (event) => {
        const pcm16Data = event.data;
        if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
          wsRef.current.send(pcm16Data.buffer);
        }
      };

      setRecordingTime(0);
      if (timerRef.current) clearInterval(timerRef.current);
      timerRef.current = setInterval(() => {
        setRecordingTime(prev => prev + 1);
      }, 1000);

      setIsRecording(true);
      setConnectionStatus('Live Annotation Active');
    } catch (err) {
      console.error('[AudioRecorder] Error starting recording:', err);
      setConnectionStatus('Gagal Terhubung');
      if (showToast) showToast(`Gagal merekam: ${err.message}`, 'error', 4000);
    }
  };

  const stopRecording = () => {
    if (animFrameRef.current) {
      cancelAnimationFrame(animFrameRef.current);
      animFrameRef.current = null;
    }
    if (timerRef.current) {
      clearInterval(timerRef.current);
      timerRef.current = null;
    }
    if (mediaStreamRef.current) {
      mediaStreamRef.current.getTracks().forEach((track) => track.stop());
      mediaStreamRef.current = null;
    }
    if (audioContextRef.current) {
      audioContextRef.current.close();
      audioContextRef.current = null;
    }
    analyserRef.current = null;
    setIsRecording(false);
    setConnectionStatus('Connected (Paused)');
  };

  const uploadAudioFile = async (file, templateType = 'general') => {
    if (!file) return;
    setIsUploading(true);
    if (showToast) showToast(`Mengunggah file "${file.name}"...`, 'info', 3000);

    try {
      const formData = new FormData();
      formData.append('file', file);
      formData.append('template_type', templateType);

      const res = await fetch(`${API_BASE_URL}/api/meeting/upload-transcribe`, {
        method: 'POST',
        body: formData
      });

      if (!res.ok) {
        const errData = await res.json();
        throw new Error(errData.detail || 'Gagal memproses file audio');
      }

      const data = await res.json();
      if (onTranscriptUpdate && data.transcript) {
        onTranscriptUpdate(null, data.transcript);
      }
      if (onAnnotationUpdate && data.annotations) {
        onAnnotationUpdate(data.annotations);
      }
      if (showToast) showToast(`Berhasil mentranskripsi file "${file.name}"!`, 'success', 3500);
    } catch (err) {
      console.error('[UploadAudio] Error:', err);
      if (showToast) showToast(`Gagal memproses file: ${err.message}`, 'error', 5000);
    } finally {
      setIsUploading(false);
    }
  };

  const setTemplate = (templateType) => {
    if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
      wsRef.current.send(
        JSON.stringify({
          type: 'SET_TEMPLATE',
          data: { template: templateType }
        })
      );
    }
  };

  const renameSpeaker = (rawName, customName) => {
    if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
      wsRef.current.send(
        JSON.stringify({
          type: 'RENAME_SPEAKER',
          data: { raw_name: rawName, custom_name: customName }
        })
      );
    }
  };

  const updateConfig = (configData) => {
    if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
      wsRef.current.send(
        JSON.stringify({
          type: 'UPDATE_CONFIG',
          data: configData
        })
      );
    }
  };

  const requestAIAnnotation = () => {
    if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
      wsRef.current.send(
        JSON.stringify({
          type: 'REQUEST_ANNOTATION',
          data: {}
        })
      );
    }
  };

  const mins = Math.floor(recordingTime / 60).toString().padStart(2, '0');
  const secs = (recordingTime % 60).toString().padStart(2, '0');
  const formattedTime = `${mins}:${secs}`;

  return {
    isRecording,
    isConnected,
    isUploading,
    connectionStatus,
    recordingTime,
    formattedTime,
    audioSource,
    setAudioSource,
    audioDevices,
    selectedDeviceId,
    setSelectedDeviceId,
    refreshAudioDevices,
    startRecording,
    stopRecording,
    uploadAudioFile,
    setTemplate,
    renameSpeaker,
    updateConfig,
    requestAIAnnotation
  };
}
