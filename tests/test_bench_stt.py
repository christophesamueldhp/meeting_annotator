import unittest
from tests.bench_stt import STTBenchmarkRunner

class TestBenchSTT(unittest.TestCase):
    def test_benchmark_runner_init(self):
        runner = STTBenchmarkRunner()
        self.assertIsNotNone(runner)
        results = runner.run_benchmark(max_samples=1)
        self.assertIsInstance(results, list)
        self.assertGreater(len(results), 0)
        self.assertIn("engine", results[0])
        self.assertIn("wer_percent", results[0])
        self.assertIn("cer_percent", results[0])
        self.assertIn("rtf", results[0])

    def test_load_samples_returns_valid_source(self):
        runner = STTBenchmarkRunner()
        samples, source = runner._load_samples()
        self.assertIsInstance(samples, list)
        self.assertGreater(len(samples), 0)
        # Source should be either FLEURS or Synthetic
        valid_sources = ["public speech corpora (atr/telkom & espnet wsj)", "google fleurs (external)", "synthetic (built-in)"]
        self.assertIn(source.lower(), valid_sources)

if __name__ == "__main__":
    unittest.main()
