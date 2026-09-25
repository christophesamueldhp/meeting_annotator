import os
import sys
import time
import wave
import logging
import argparse
import tempfile
from typing import List, Dict, Any

# Ensure root directory is in sys.path
sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.metrics import calculate_wer, calculate_cer
from tests.audio_generator import load_benchmark_samples, generate_synthetic_pcm_wav
from backend.app.services.stt_local import LocalWhisperService

logger = logging.getLogger("bench_stt")

class STTBenchmarkRunner:
    def __init__(self, model_size: str = "base"):
        self.local_service = LocalWhisperService(model_size=model_size)

    def get_wav_bytes_and_duration(self, wav_path: str) -> tuple:
        """Reads PCM bytes and duration from a 16kHz mono WAV file."""
        with wave.open(wav_path, "rb") as wf:
            frames = wf.getnframes()
            rate = wf.getframerate()
            duration = frames / float(rate) if rate > 0 else 0.0
            pcm_bytes = wf.readframes(frames)
        return pcm_bytes, duration

    def _load_samples(self) -> tuple:
        """Loads lightweight synthetic benchmark samples."""
        return load_benchmark_samples(), "Synthetic (built-in)"

    def run_benchmark(self, max_samples: int = None) -> List[Dict[str, Any]]:
        """Runs accuracy and latency benchmark over dataset samples."""
        samples, source = self._load_samples()
        if max_samples:
            samples = samples[:max_samples]

        print(f"\n📦 Data source: {source}  ({len(samples)} samples)")

        benchmark_results = []

        with tempfile.TemporaryDirectory() as tmp_dir:
            for sample in samples:
                sample_id = sample["id"]
                ref_text = sample["reference_text"]
                lang = sample.get("language", "id")
                
                audio_path = os.path.join(tmp_dir, f"{sample_id}.wav")
                generate_synthetic_pcm_wav(audio_path, duration_sec=3.0)

                pcm_bytes, duration = self.get_wav_bytes_and_duration(audio_path)

                # Benchmark Local Faster-Whisper
                t0 = time.perf_counter()
                local_res = self.local_service.transcribe_pcm(pcm_bytes, sample_rate=16000, language=lang)
                t1 = time.perf_counter()
                
                elapsed = t1 - t0
                hyp_text = local_res["transcript"] if (local_res and "transcript" in local_res) else ""
                
                wer = calculate_wer(ref_text, hyp_text)
                cer = calculate_cer(ref_text, hyp_text)
                rtf = elapsed / duration if duration > 0 else 0.0

                benchmark_results.append({
                    "sample_id": sample_id,
                    "engine": "Local Faster-Whisper",
                    "language": lang,
                    "audio_duration_sec": round(duration, 2),
                    "processing_time_sec": round(elapsed, 3),
                    "rtf": round(rtf, 3),
                    "wer_percent": round(wer * 100, 2),
                    "cer_percent": round(cer * 100, 2),
                    "reference_text": ref_text,
                    "hypothesis_text": hyp_text,
                    "source": sample.get("source", "synthetic"),
                })

        return benchmark_results

    def print_report(self, results: List[Dict[str, Any]]):
        """Prints a formatted ASCII report table of the benchmark results."""
        print("\n" + "="*100)
        print(f"{'STT ACCURACY & PERFORMANCE BENCHMARK REPORT':^100}")
        print("="*100)
        print(f"{'SAMPLE ID':<22} | {'ENGINE':<22} | {'LANG':<4} | {'DUR(s)':<6} | {'TIME(s)':<7} | {'RTF':<6} | {'WER(%)':<7} | {'CER(%)':<7}")
        print("-" * 100)
        for r in results:
            print(f"{r['sample_id']:<22} | {r['engine']:<22} | {r['language']:<4} | {r['audio_duration_sec']:<6} | {r['processing_time_sec']:<7} | {r['rtf']:<6} | {r['wer_percent']:<7} | {r['cer_percent']:<7}")

        # Print per-language averages
        langs = sorted(set(r["language"] for r in results))
        print("-" * 100)
        for lang in langs:
            lang_results = [r for r in results if r["language"] == lang]
            avg_wer = sum(r["wer_percent"] for r in lang_results) / len(lang_results)
            avg_cer = sum(r["cer_percent"] for r in lang_results) / len(lang_results)
            avg_rtf = sum(r["rtf"] for r in lang_results) / len(lang_results)
            print(f"{'AVG ' + lang.upper():<22} | {'':<22} | {lang:<4} | {'':<6} | {'':<7} | {avg_rtf:<6.3f} | {avg_wer:<7.2f} | {avg_cer:<7.2f}")
        print("="*100 + "\n")


def main():
    parser = argparse.ArgumentParser(description="STT Accuracy & Performance Benchmark")
    parser.add_argument("--max", type=int, default=None,
                        help="Max total samples to benchmark (default: all)")
    args = parser.parse_args()

    logging.basicConfig(level=logging.INFO, format="%(message)s")

    runner = STTBenchmarkRunner()
    results = runner.run_benchmark(max_samples=args.max)
    runner.print_report(results)


if __name__ == "__main__":
    main()
