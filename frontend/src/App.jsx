import React, { useState, useCallback } from 'react';
import Header from './components/Header';
import AudioControls from './components/AudioControls';
import LiveTranscript from './components/LiveTranscript';
import SpeakerManager from './components/SpeakerManager';
import SettingsModal from './components/SettingsModal';
import Toast from './components/Toast';
import { useAudioRecorder } from './hooks/useAudioRecorder';
import { useToast } from './hooks/useToast';
import { 
  downloadMarkdownReport, 
  downloadJsonReport, 
  downloadDocxReport, 
  downloadPdfReport 
} from './utils/exportHelpers';

export default function App() {
  const [segments, setSegments] = useState([]);
  const [interimSegment, setInterimSegment] = useState(null);
  const [annotations, setAnnotations] = useState(null);
  const [audioLevel, setAudioLevel] = useState(-100);
  const [speakerMap, setSpeakerMap] = useState({});
  const [selectedTemplate, setSelectedTemplate] = useState('general');
  const [viewMode, setViewMode] = useState('transcript'); // 'transcript' (STT Focus) | 'split' | 'notes'
  const [completedTaskIds, setCompletedTaskIds] = useState([]);

  const [isSpeakerManagerOpen, setIsSpeakerManagerOpen] = useState(false);
  const [isSettingsOpen, setIsSettingsOpen] = useState(false);

  const { toast, showToast, hideToast } = useToast();

  const handleToggleTaskStatus = (taskIndex) => {
    setCompletedTaskIds(prev => 
      prev.includes(taskIndex)
        ? prev.filter(id => id !== taskIndex)
        : [...prev, taskIndex]
    );
  };

  const handleTranscriptUpdate = useCallback((newSegment, allSegments, interimSeg) => {
    if (interimSeg !== undefined) {
      setInterimSegment(interimSeg);
    }
    if (allSegments) {
      setSegments(allSegments);
      const map = {};
      allSegments.forEach(s => {
        if (s.speaker_raw) {
          map[s.speaker_raw] = s.speaker || s.speaker_raw;
        }
      });
      setSpeakerMap(map);
    } else if (newSegment) {
      setSegments(prev => [...prev, newSegment]);
      setInterimSegment(null);
    }
  }, []);

  const handleAnnotationUpdate = useCallback((newAnnotations) => {
    setAnnotations(newAnnotations);
  }, []);

  const handleAudioLevel = useCallback((db) => {
    setAudioLevel(db);
  }, []);

  const recorder = useAudioRecorder(
    handleTranscriptUpdate,
    handleAnnotationUpdate,
    handleAudioLevel,
    showToast
  );

  const handleRenameSpeaker = (rawName, customName) => {
    recorder.renameSpeaker(rawName, customName);
    setSpeakerMap(prev => ({ ...prev, [rawName]: customName }));
    setSegments(prev => prev.map(s => s.speaker_raw === rawName ? { ...s, speaker: customName } : s));
  };

  const handleSelectTemplate = (templateType) => {
    setSelectedTemplate(templateType);
    recorder.setTemplate(templateType);
  };

  const handleUploadFile = (file) => {
    recorder.uploadAudioFile(file, selectedTemplate);
  };

  const handleExportMarkdown = () => downloadMarkdownReport('Catatan Rapat Live Annotator', segments, annotations);
  const handleExportJson = () => downloadJsonReport('Catatan Rapat Live Annotator', segments, annotations);
  const handleExportDocx = () => downloadDocxReport('Catatan Rapat Live Annotator', segments, annotations);
  const handleExportPdf = () => downloadPdfReport('Catatan Rapat Live Annotator', segments, annotations);

  return (
    <div style={{ maxWidth: '1440px', margin: '0 auto', padding: '24px' }}>
      
      {/* Top Header with Waveform & Multi-Format Exporters */}
      <Header
        connectionStatus={recorder.connectionStatus}
        isRecording={recorder.isRecording}
        audioLevel={audioLevel}
        speakerCount={Object.keys(speakerMap).length || 2}
        viewMode={viewMode}
        onSelectViewMode={setViewMode}
        onOpenSettings={() => setIsSettingsOpen(true)}
        onOpenSpeakerManager={() => setIsSpeakerManagerOpen(true)}
        onExportMarkdown={handleExportMarkdown}
        onExportJson={handleExportJson}
        onExportDocx={handleExportDocx}
        onExportPdf={handleExportPdf}
      />

      {/* Main Control Toolbar */}
      <AudioControls
        isRecording={recorder.isRecording}
        isUploading={recorder.isUploading}
        audioLevel={audioLevel}
        formattedTime={recorder.formattedTime}
        audioSource={recorder.audioSource}
        setAudioSource={recorder.setAudioSource}
        audioDevices={recorder.audioDevices}
        selectedDeviceId={recorder.selectedDeviceId}
        setSelectedDeviceId={recorder.setSelectedDeviceId}
        onRefreshDevices={recorder.refreshAudioDevices}
        onStart={recorder.startRecording}
        onStop={recorder.stopRecording}
        onUploadFile={handleUploadFile}
      />

      {/* Main Single-Column Focused Grid */}
      <div style={{ display: 'grid', gridTemplateColumns: '1fr', gap: '24px' }}>
        <LiveTranscript
          segments={segments}
          interimSegment={interimSegment}
          onRenameSpeaker={handleRenameSpeaker}
        />
      </div>

      {/* Modals & Toast */}
      <SpeakerManager
        isOpen={isSpeakerManagerOpen}
        onClose={() => setIsSpeakerManagerOpen(false)}
        speakerMap={speakerMap}
        onRenameSpeaker={handleRenameSpeaker}
      />

      <SettingsModal
        isOpen={isSettingsOpen}
        onClose={() => setIsSettingsOpen(false)}
        onSaveConfig={recorder.updateConfig}
      />

      <Toast toast={toast} onClose={hideToast} />

    </div>
  );
}
