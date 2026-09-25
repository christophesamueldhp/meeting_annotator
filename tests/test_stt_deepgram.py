import sys
import os
import unittest

sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

class TestSTTDeepgram(unittest.TestCase):
    def test_word_level_speaker_splitting(self):
        try:
            from backend.app.services.stt_deepgram import DeepgramStreamingService
        except ImportError as e:
            self.skipTest(f"Skipping Deepgram test due to missing dependency: {e}")

        svc = DeepgramStreamingService()

        # Case 1: Multi-speaker single frame (Speaker 0 -> Speaker 1 -> Speaker 2)
        words = [
            {"word": "Halo", "speaker": 0},
            {"word": "selamat", "speaker": 0},
            {"word": "pagi", "speaker": 0},
            {"word": "juga", "speaker": 1},
            {"word": "Budi", "speaker": 1},
            {"word": "bagaimana", "speaker": 2},
            {"word": "kabar", "speaker": 2}
        ]
        
        sub_segments = svc.group_words_by_speaker(words, alt_transcript="Halo selamat pagi juga Budi bagaimana kabar", is_final=True)
        
        self.assertEqual(len(sub_segments), 3, f"Expected 3 sub-segments, got {len(sub_segments)}")
        self.assertEqual(sub_segments[0]["speaker"], "Speaker 0")
        self.assertEqual(sub_segments[0]["transcript"], "Halo selamat pagi")
        self.assertEqual(sub_segments[1]["speaker"], "Speaker 1")
        self.assertEqual(sub_segments[1]["transcript"], "juga Budi")
        self.assertEqual(sub_segments[2]["speaker"], "Speaker 2")
        self.assertEqual(sub_segments[2]["transcript"], "bagaimana kabar")

        # Case 2: Empty words array fallback
        fallback_segments = svc.group_words_by_speaker([], alt_transcript="Suara tanpa rincian kata", is_final=True)
        self.assertEqual(len(fallback_segments), 1)
        self.assertEqual(fallback_segments[0]["speaker"], "Speaker 0")
        self.assertEqual(fallback_segments[0]["transcript"], "Suara tanpa rincian kata")

if __name__ == "__main__":
    unittest.main()
