use std::fs::File;
use std::path::Path;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::{Error, Result};

pub const SAMPLE_RATE: u32 = 16_000;

fn audio_err(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Audio(format!("{}: {e}", path.display()))
}

/// Decode WAV/MP3/M4A/FLAC/OGG to mono f32 at the file's native sample rate.
pub fn decode_mono(path: &Path) -> Result<(Vec<f32>, u32)> {
    let mut mono = Vec::new();
    let rate = decode_packets(path, |_, _, samples| {
        mono.extend_from_slice(samples);
        Ok(())
    })?;
    Ok((mono, rate))
}

/// Decodes `path` packet by packet, handing `on_samples` the sample rate, the track's frame
/// count when the container states it, and the packet's mono samples. Returns the sample rate.
fn decode_packets(
    path: &Path,
    mut on_samples: impl FnMut(u32, Option<u64>, &[f32]) -> Result<()>,
) -> Result<u32> {
    let file = File::open(path).map_err(|e| audio_err(path, e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| audio_err(path, e))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| audio_err(path, "no audio track"))?;
    let track_id = track.id;
    let frames = track.num_frames;
    let params = track
        .codec_params
        .as_ref()
        .ok_or_else(|| audio_err(path, "no codec parameters"))?
        .audio()
        .ok_or_else(|| audio_err(path, "not an audio track"))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| audio_err(path, e))?;

    let mut mono = Vec::new();
    let mut rate = 0u32;
    let mut interleaved: Vec<f32> = Vec::new();
    while let Some(packet) = format.next_packet().map_err(|e| audio_err(path, e))? {
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(SymError::DecodeError(_)) => continue, // skip a corrupt packet
            Err(e) => return Err(audio_err(path, e)),
        };
        rate = buf.spec().rate();
        let channels = buf.spec().channels().count();
        buf.copy_to_vec_interleaved(&mut interleaved); // resizes and overwrites
        mono.clear();
        mono.extend(
            interleaved
                .chunks_exact(channels)
                .map(|f| f.iter().sum::<f32>() / channels as f32),
        );
        on_samples(rate, frames, &mono)?;
    }
    if rate == 0 {
        return Err(audio_err(path, "no audio decoded"));
    }
    Ok(rate)
}

pub fn resample(input: &[f32], from: u32, to: u32) -> Result<Vec<f32>> {
    if from == to {
        return Ok(input.to_vec());
    }
    let err = |e: &dyn std::fmt::Display| Error::Audio(format!("resample {from}->{to} Hz: {e}"));
    let mut resampler = Fft::<f32>::new(from as usize, to as usize, 1024, 1, FixedSync::Input)
        .map_err(|e| err(&e))?;
    let adapter = InterleavedSlice::new(input, 1, input.len()).map_err(|e| err(&e))?;
    // rubato 5.0.0's process_all trims the startup delay incorrectly (it moves only `delay`
    // frames), so drive the chunks here and drop the delay ourselves.
    let delay = resampler.output_delay();
    let expected = (input.len() as u64 * to as u64).div_ceil(from as u64) as usize;
    let mut out = vec![0.0f32; resampler.process_all_needed_output_len(input.len())];
    let out_len = out.len();
    let mut out_adapter = InterleavedSlice::new_mut(&mut out, 1, out_len).map_err(|e| err(&e))?;
    let mut indexing = Indexing::default();
    while indexing.output_offset < delay + expected {
        let left = input.len() - indexing.input_offset;
        // A short final chunk is zero-padded; past the end, zeros flush the filter.
        indexing.partial_len = (left < resampler.input_frames_next()).then_some(left);
        let (n_in, n_out) = resampler
            .process_into_buffer(&adapter, &mut out_adapter, Some(&indexing))
            .map_err(|e| err(&e))?;
        // `n_in` is the full chunk size even for a partial chunk.
        indexing.input_offset += n_in.min(left);
        indexing.output_offset += n_out;
    }
    out.drain(..delay);
    out.truncate(expected);
    Ok(out)
}

/// Resamples audio that arrives in chunks (e.g. microphone callbacks) to 16 kHz.
/// The concatenated output equals [`resample`] over the concatenated input.
pub struct StreamResampler {
    resampler: Option<Fft<f32>>,
    from: u32,
    pending: Vec<f32>,
    received: u64,
    /// Output frames still to drop for the filter's startup delay.
    skip: usize,
    emitted: u64,
}

impl StreamResampler {
    pub fn new(from: u32) -> Result<Self> {
        let resampler = if from == SAMPLE_RATE {
            None
        } else {
            Some(
                Fft::<f32>::new(
                    from as usize,
                    SAMPLE_RATE as usize,
                    1024,
                    1,
                    FixedSync::Input,
                )
                .map_err(|e| resample_err(from, &e))?,
            )
        };
        let skip = resampler.as_ref().map_or(0, |r| r.output_delay());
        Ok(Self {
            resampler,
            from,
            pending: Vec::new(),
            received: 0,
            skip,
            emitted: 0,
        })
    }

    pub fn push(&mut self, input: &[f32]) -> Result<Vec<f32>> {
        self.received += input.len() as u64;
        let Some(resampler) = self.resampler.as_mut() else {
            return Ok(input.to_vec());
        };
        self.pending.extend_from_slice(input);
        let mut raw = Vec::new();
        let mut used = 0;
        while self.pending.len() - used >= resampler.input_frames_next() {
            let n = resampler.input_frames_next();
            raw.extend(process_chunk(
                resampler,
                &self.pending[used..used + n],
                None,
                self.from,
            )?);
            used += n;
        }
        self.pending.drain(..used);
        Ok(self.take(raw))
    }

    /// Flushes the filter; call once after the last `push`.
    pub fn finish(mut self) -> Result<Vec<f32>> {
        let Some(mut resampler) = self.resampler.take() else {
            return Ok(Vec::new());
        };
        let expected = (self.received * SAMPLE_RATE as u64).div_ceil(self.from as u64);
        let mut rest = std::mem::take(&mut self.pending);
        let mut out = Vec::new();
        while self.emitted < expected {
            // A short final chunk is zero-padded; after it, zeros flush the filter.
            let raw = process_chunk(&mut resampler, &rest, Some(rest.len()), self.from)?;
            rest.clear();
            out.extend(self.take(raw));
        }
        let extra = (self.emitted - expected) as usize;
        out.truncate(out.len() - extra);
        Ok(out)
    }

    fn take(&mut self, mut raw: Vec<f32>) -> Vec<f32> {
        let drop = self.skip.min(raw.len());
        raw.drain(..drop);
        self.skip -= drop;
        self.emitted += raw.len() as u64;
        raw
    }
}

fn resample_err(from: u32, e: &dyn std::fmt::Display) -> Error {
    Error::Audio(format!("resample {from}->{SAMPLE_RATE} Hz: {e}"))
}

fn process_chunk(
    resampler: &mut Fft<f32>,
    chunk: &[f32],
    partial: Option<usize>,
    from: u32,
) -> Result<Vec<f32>> {
    let input = InterleavedSlice::new(chunk, 1, chunk.len()).map_err(|e| resample_err(from, &e))?;
    let mut buf = vec![0.0f32; resampler.output_frames_max()];
    let len = buf.len();
    let mut output =
        InterleavedSlice::new_mut(&mut buf, 1, len).map_err(|e| resample_err(from, &e))?;
    let indexing = Indexing {
        partial_len: partial,
        ..Default::default()
    };
    let (_, n_out) = resampler
        .process_into_buffer(&input, &mut output, Some(&indexing))
        .map_err(|e| resample_err(from, &e))?;
    buf.truncate(n_out);
    Ok(buf)
}

/// Decode and resample to 16 kHz mono.
/// Resamples while decoding, so the audio is never held at its native rate as well.
pub fn load_16k(path: &Path) -> Result<Vec<f32>> {
    let mut out = Vec::new();
    let mut stream: Option<StreamResampler> = None;
    decode_packets(path, |rate, frames, samples| {
        if out.capacity() == 0
            && let Some(frames) = frames
        {
            // Sized once: growing by doubling would briefly need up to three times the audio.
            // A wrong header must not abort on a huge request, so a failure is ignored.
            let _ =
                out.try_reserve_exact((frames * SAMPLE_RATE as u64).div_ceil(rate as u64) as usize);
        }
        if rate == SAMPLE_RATE {
            out.extend_from_slice(samples);
        } else {
            let stream = match &mut stream {
                Some(s) => s,
                None => stream.insert(StreamResampler::new(rate)?),
            };
            out.extend(stream.push(samples)?);
        }
        Ok(())
    })?;
    if let Some(stream) = stream {
        out.extend(stream.finish()?);
    }
    Ok(out)
}

pub fn seconds(samples: usize) -> f64 {
    samples as f64 / SAMPLE_RATE as f64
}

/// Samples between `start` and `end` seconds, clamped to the buffer.
pub fn slice(pcm: &[f32], start: f64, end: f64) -> &[f32] {
    let b = ((end.max(0.0) * SAMPLE_RATE as f64) as usize).min(pcm.len());
    let a = ((start.max(0.0) * SAMPLE_RATE as f64) as usize).min(b);
    &pcm[a..b]
}

/// 16-bit PCM mono WAV bytes.
pub fn wav_bytes(pcm: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

pub fn wav_bytes_16k(pcm: &[f32]) -> Vec<u8> {
    wav_bytes(pcm, SAMPLE_RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, seconds: f64) -> Vec<f32> {
        let n = (rate as f64 * seconds) as usize;
        (0..n)
            .map(|i| {
                (0.5 * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / rate as f64).sin()) as f32
            })
            .collect()
    }

    #[test]
    fn wav_bytes_roundtrip_through_decoder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let pcm = sine(SAMPLE_RATE, 1.0);
        std::fs::write(&path, wav_bytes(&pcm, SAMPLE_RATE)).unwrap();
        let (decoded, rate) = decode_mono(&path).unwrap();
        assert_eq!(rate, SAMPLE_RATE);
        assert_eq!(decoded.len(), pcm.len());
        assert!((decoded[100] - pcm[100]).abs() < 1e-3);
    }

    #[test]
    fn load_16k_resamples_other_rates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.wav");
        std::fs::write(&path, wav_bytes(&sine(44_100, 1.0), 44_100)).unwrap();
        let pcm = load_16k(&path).unwrap();
        assert!((pcm.len() as i64 - 16_000).abs() <= 1, "len {}", pcm.len());
    }

    #[test]
    fn load_16k_equals_decoding_then_resampling() {
        let dir = tempfile::tempdir().unwrap();
        for rate in [16_000, 44_100, 48_000] {
            let path = dir.path().join(format!("{rate}.wav"));
            std::fs::write(&path, wav_bytes(&sine(rate, 3.0), rate)).unwrap();
            let (decoded, _) = decode_mono(&path).unwrap();
            let expected = resample(&decoded, rate, SAMPLE_RATE).unwrap();
            let pcm = load_16k(&path).unwrap();
            assert_eq!(pcm.len(), expected.len(), "{rate} Hz");
            let max_diff = pcm
                .iter()
                .zip(&expected)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(max_diff < 1e-6, "{rate} Hz: max diff {max_diff}");
        }
    }

    /// Resamples `n` frames of the 220 Hz test sine and checks size and every sample
    /// against the ideal 16 kHz sine, skipping 2 ms at each end for filter edge effects.
    fn assert_resampled_sine(from: u32, n: usize) {
        let input = sine(from, n as f64 / from as f64);
        assert_eq!(input.len(), n);
        let out = resample(&input, from, SAMPLE_RATE).unwrap();
        let expected = (n as f64 * SAMPLE_RATE as f64 / from as f64).round() as i64;
        let margin = SAMPLE_RATE as usize / 500;
        let max_err = (margin..out.len().saturating_sub(margin))
            .map(|i| {
                let ideal = 0.5
                    * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / SAMPLE_RATE as f64).sin();
                (out[i] as f64 - ideal).abs()
            })
            .fold(0.0, f64::max);
        eprintln!(
            "{from} Hz x {n}: len {} (expected {expected}), max error {max_err:.4}",
            out.len()
        );
        assert!(
            (out.len() as i64 - expected).abs() <= 1,
            "{from} Hz: len {} != {expected}",
            out.len()
        );
        assert!(max_err < 0.02, "{from} Hz: max error {max_err}");
    }

    #[test]
    fn resample_matches_ideal_sine() {
        for from in [44_100, 48_000, 8_000] {
            assert_resampled_sine(from, from as usize);
        }
    }

    #[test]
    fn resample_short_input_is_aligned() {
        assert_resampled_sine(48_000, 800);
    }

    #[test]
    fn missing_file_is_an_audio_error_naming_the_path() {
        let err = load_16k(std::path::Path::new("/nope/missing.wav")).unwrap_err();
        assert!(
            matches!(err, Error::Audio(ref m) if m.contains("missing.wav")),
            "{err}"
        );
    }

    #[test]
    fn slice_clamps_to_bounds() {
        let pcm = vec![0.0f32; 32_000];
        assert_eq!(slice(&pcm, 0.5, 1.0).len(), 8_000);
        assert_eq!(slice(&pcm, -1.0, 5.0).len(), 32_000);
        assert_eq!(slice(&pcm, 3.0, 4.0).len(), 0);
        assert_eq!(seconds(8_000), 0.5);
    }

    #[test]
    fn wav_header_is_44_bytes() {
        let bytes = wav_bytes_16k(&[0.0; 10]);
        assert_eq!(bytes.len(), 44 + 20);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
    }

    #[test]
    fn stream_resampler_matches_one_shot_resample() {
        for from in [44_100u32, 48_000] {
            let input = sine(from, 1.3);
            let expected = resample(&input, from, SAMPLE_RATE).unwrap();
            let mut r = StreamResampler::new(from).unwrap();
            let mut out = Vec::new();
            // uneven chunk sizes, like audio callbacks
            for chunk in input.chunks(333) {
                out.extend(r.push(chunk).unwrap());
            }
            out.extend(r.finish().unwrap());
            assert_eq!(out.len(), expected.len(), "{from} Hz");
            let max = out
                .iter()
                .zip(&expected)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(max < 1e-6, "{from} Hz: max diff {max}");
        }
    }

    #[test]
    fn stream_resampler_passes_16k_through_and_handles_empty_input() {
        let input = sine(SAMPLE_RATE, 0.1);
        let mut r = StreamResampler::new(SAMPLE_RATE).unwrap();
        let mut out = r.push(&input).unwrap();
        out.extend(r.finish().unwrap());
        assert_eq!(out, input);
        assert!(
            StreamResampler::new(48_000)
                .unwrap()
                .finish()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn stream_resampler_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<StreamResampler>();
    }
}
