import unittest
import numpy as np
from backend.app.services.stt_local import LocalSpeakerDiarizer
from backend.app.services.vad import VADService

class TestDiarizerAndVAD(unittest.TestCase):
    def test_local_speaker_diarizer_initialization(self):
        diarizer = LocalSpeakerDiarizer(delta_new=0.35)
        self.assertEqual(diarizer.delta_new, 0.35)
        self.assertEqual(len(diarizer.speaker_centroids), 0)

    def test_local_speaker_diarizer_clustering(self):
        diarizer = LocalSpeakerDiarizer(delta_new=0.35)
        
        # Generate dummy 16kHz PCM audio buffers (1 second of synthetic sine wave)
        t = np.linspace(0, 1.0, 16000)
        audio1 = (0.5 * np.sin(2 * np.pi * 440 * t) * 32767).astype(np.int16).tobytes()
        audio2 = (0.5 * np.sin(2 * np.pi * 880 * t) * 32767).astype(np.int16).tobytes()
        
        spk_id1, label1 = diarizer.identify_speaker(audio1)
        self.assertEqual(spk_id1, 0)
        self.assertEqual(label1, "Speaker 0")
        
        # Second chunk with different acoustic frequency should assign speaker or match centroid
        spk_id2, label2 = diarizer.identify_speaker(audio2)
        self.assertIn("Speaker", label2)

    def test_vad_utterance_boundary_detection(self):
        vad = VADService()
        
        # Initial speech chunk
        b1 = vad.check_utterance_boundary(is_speech_chunk=True, chunk_duration_ms=100.0)
        self.assertFalse(b1)
        
        # 400ms silence should not trigger boundary (>500ms threshold)
        for _ in range(4):
            b = vad.check_utterance_boundary(is_speech_chunk=False, chunk_duration_ms=100.0)
            self.assertFalse(b)
            
        # 5th silence chunk (reaching 500ms continuous silence after speech) should trigger boundary
        b5 = vad.check_utterance_boundary(is_speech_chunk=False, chunk_duration_ms=100.0)
        self.assertTrue(b5)

if __name__ == "__main__":
    unittest.main()
