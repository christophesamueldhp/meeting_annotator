import unittest
from tests.metrics import normalize_text, calculate_wer, calculate_cer

class TestMetrics(unittest.TestCase):
    def test_normalize_text(self):
        raw = " Halo, Selamat Pagi!  Ini   Tes 123. "
        expected = "halo selamat pagi ini tes 123"
        self.assertEqual(normalize_text(raw), expected)

    def test_calculate_wer_exact_match(self):
        ref = "halo selamat pagi"
        hyp = "halo selamat pagi"
        self.assertEqual(calculate_wer(ref, hyp), 0.0)

    def test_calculate_wer_with_errors(self):
        ref = "halo selamat pagi Budi"
        hyp = "halo selamat malam Budi"  # 1 substitution out of 4 words
        self.assertEqual(calculate_wer(ref, hyp), 0.25)

    def test_calculate_cer(self):
        ref = "halo"
        hyp = "halo"
        self.assertEqual(calculate_cer(ref, hyp), 0.0)
        
        ref = "halo"
        hyp = "hallo" # 1 insertion
        self.assertEqual(calculate_cer(ref, hyp), 0.25)

if __name__ == "__main__":
    unittest.main()
