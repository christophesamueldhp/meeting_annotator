import os
import wave
import unittest
import tempfile
from tests.audio_generator import generate_synthetic_pcm_wav, load_benchmark_samples

class TestAudioGenerator(unittest.TestCase):
    def test_generate_synthetic_pcm_wav(self):
        with tempfile.TemporaryDirectory() as tmp_dir:
            wav_path = os.path.join(tmp_dir, "test_tone.wav")
            duration = 2.0  # 2 seconds
            generate_synthetic_pcm_wav(wav_path, duration_sec=duration, sample_rate=16000)
            
            self.assertTrue(os.path.exists(wav_path))
            with wave.open(wav_path, 'rb') as wf:
                self.assertEqual(wf.getnchannels(), 1)
                self.assertEqual(wf.getsampwidth(), 2)
                self.assertEqual(wf.getframerate(), 16000)
                self.assertEqual(wf.getnframes(), int(16000 * duration))

    def test_load_benchmark_samples(self):
        samples = load_benchmark_samples()
        self.assertIsInstance(samples, list)
        self.assertGreater(len(samples), 0)
        self.assertIn("id", samples[0])
        self.assertIn("reference_text", samples[0])
        self.assertIn("language", samples[0])

if __name__ == "__main__":
    unittest.main()
