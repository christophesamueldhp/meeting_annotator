use std::fs::File;
use std::path::Path;

use flacenc::component::BitRepr;
use flacenc::error::Verify;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase, Timestamp};

use crate::{Error, Result};

pub const SAMPLE_RATE: u32 = 16_000;
pub(crate) const WAV_HEADER_BYTES: usize = 44;
const MAX_INITIAL_RESERVE_SAMPLES: usize = SAMPLE_RATE as usize * 3600;

fn audio_err(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Audio(format!("{}: {e}", path.display()))
}

/// Decode WAV/MP3/M4A/FLAC/OGG to mono f32 at the file's native sample rate.
pub fn decode_mono(path: &Path) -> Result<(Vec<f32>, u32)> {
    let mut mono = Vec::new();
    let rate = decode_packets(path, |_, _, samples| {
        mono.extend_from_slice(samples);
        Ok(true)
    })?;
    Ok((mono, rate))
}

/// Decode only a time range to mono at the native rate, seeking when supported and falling back to sequential decode.
pub fn decode_range_mono(path: &Path, start: f64, end: f64) -> Result<(Vec<f32>, u32)> {
    if !start.is_finite() || !end.is_finite() || end <= start || end <= 0.0 {
        return Ok((Vec::new(), SAMPLE_RATE));
    }
    let start = start.max(0.0);
    if start > 0.0
        && let Some(result) = decode_range_seek(path, start, end)?
    {
        return Ok(result);
    }
    let mut out = Vec::new();
    let mut offset = 0usize;
    let rate = decode_packets(path, |rate, _, samples| {
        let start = (start * f64::from(rate)) as usize;
        let end = (end * f64::from(rate)).ceil() as usize;
        let first = start.saturating_sub(offset).min(samples.len());
        let last = end.saturating_sub(offset).min(samples.len());
        if first < last {
            out.extend_from_slice(&samples[first..last]);
        }
        offset = offset.saturating_add(samples.len());
        Ok(offset < end)
    })?;
    Ok((out, rate))
}

fn pts_to_sample(
    pts: Timestamp,
    start_ts: Timestamp,
    time_base: TimeBase,
    rate: u32,
) -> Option<usize> {
    let rel = pts.get().checked_sub(start_ts.get())?;
    if rel < 0 {
        return Some(0);
    }
    let numer = u128::from(time_base.numer.get());
    let denom = u128::from(time_base.denom.get());
    let sample = (rel as u128)
        .checked_mul(numer)?
        .checked_mul(u128::from(rate))?
        .checked_add(denom / 2)?
        / denom;
    usize::try_from(sample).ok()
}

fn decode_range_seek(path: &Path, start: f64, end: f64) -> Result<Option<(Vec<f32>, u32)>> {
    let Some(seek_time) = Time::try_from_secs_f64(start) else {
        return Ok(None);
    };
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
    let Some(time_base) = track.time_base else {
        return Ok(None);
    };
    let start_ts = track.start_ts;
    let params = track
        .codec_params
        .as_ref()
        .ok_or_else(|| audio_err(path, "no codec parameters"))?
        .audio()
        .ok_or_else(|| audio_err(path, "not an audio track"))?;
    let params_rate = params.sample_rate;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| audio_err(path, e))?;

    let target = SeekTo::Time {
        time: seek_time,
        track_id: Some(track_id),
    };
    let seeked = match format.seek(SeekMode::Coarse, target) {
        Ok(seeked) if seeked.actual_ts <= seeked.required_ts => seeked,
        Ok(_) => match format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time: seek_time,
                track_id: Some(track_id),
            },
        ) {
            Ok(seeked) if seeked.actual_ts <= seeked.required_ts => seeked,
            _ => return Ok(None),
        },
        Err(_) => return Ok(None),
    };
    let _ = seeked;
    decoder.reset();

    let mut out = Vec::new();
    let mut mono = Vec::new();
    let mut rate = 0u32;
    let mut interleaved: Vec<f32> = Vec::new();
    let mut offset: Option<usize> = None;
    while let Some(packet) = format.next_packet().map_err(|e| audio_err(path, e))? {
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(audio_err(path, e)),
        };
        let packet_rate = buf.spec().rate();
        if packet_rate == 0 || (rate != 0 && rate != packet_rate) {
            return Err(audio_err(path, "invalid or changing audio sample rate"));
        }
        rate = packet_rate;
        let channels = buf.spec().channels().count();
        if channels == 0 {
            return Err(audio_err(path, "audio has no channels"));
        }
        let start_sample = (start * f64::from(rate)) as usize;
        let end_sample = (end * f64::from(rate)).ceil() as usize;
        let current_offset = match offset {
            Some(off) => off,
            None => {
                let Some(pos) = pts_to_sample(packet.pts, start_ts, time_base, rate) else {
                    return Ok(None);
                };
                if pos > start_sample {
                    return Ok(None);
                }
                pos
            }
        };
        buf.copy_to_vec_interleaved(&mut interleaved);
        let samples = if channels == 1 {
            &interleaved
        } else {
            mono.clear();
            mono.extend(
                interleaved
                    .chunks_exact(channels)
                    .map(|f| f.iter().sum::<f32>() / channels as f32),
            );
            &mono
        };
        let first = start_sample.saturating_sub(current_offset).min(samples.len());
        let last = end_sample.saturating_sub(current_offset).min(samples.len());
        if first < last {
            out.extend_from_slice(&samples[first..last]);
        }
        let next_offset = current_offset.saturating_add(samples.len());
        offset = Some(next_offset);
        if next_offset >= end_sample {
            break;
        }
    }
    if rate == 0 {
        return Ok(params_rate.filter(|&r| r > 0).map(|r| (out, r)));
    }
    Ok(Some((out, rate)))
}

fn decode_packets(
    path: &Path,
    mut on_samples: impl FnMut(u32, Option<u64>, &[f32]) -> Result<bool>,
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
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(audio_err(path, e)),
        };
        let packet_rate = buf.spec().rate();
        if packet_rate == 0 || (rate != 0 && rate != packet_rate) {
            return Err(audio_err(path, "invalid or changing audio sample rate"));
        }
        rate = packet_rate;
        let channels = buf.spec().channels().count();
        if channels == 0 {
            return Err(audio_err(path, "audio has no channels"));
        }
        buf.copy_to_vec_interleaved(&mut interleaved);
        let samples = if channels == 1 {
            &interleaved
        } else {
            mono.clear();
            mono.extend(
                interleaved
                    .chunks_exact(channels)
                    .map(|f| f.iter().sum::<f32>() / channels as f32),
            );
            &mono
        };
        if !on_samples(rate, frames, samples)? {
            break;
        }
    }
    if rate == 0 {
        return Err(audio_err(path, "no audio decoded"));
    }
    Ok(rate)
}

pub fn resample(input: &[f32], from: u32, to: u32) -> Result<Vec<f32>> {
    if input.is_empty() {
        return Ok(Vec::new());
    }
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
    let expected = ((input.len() as u64).saturating_mul(to as u64)).div_ceil(from as u64) as usize;
    let mut out = vec![0.0f32; resampler.process_all_needed_output_len(input.len())];
    let out_len = out.len();
    let mut out_adapter = InterleavedSlice::new_mut(&mut out, 1, out_len).map_err(|e| err(&e))?;
    let mut indexing = Indexing::default();
    while indexing.output_offset < delay + expected {
        let left = input.len().saturating_sub(indexing.input_offset);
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
    scratch: Vec<f32>,
    received: u64,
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
            scratch: Vec::new(),
            received: 0,
            skip,
            emitted: 0,
        })
    }

    pub fn push(&mut self, input: &[f32]) -> Result<Vec<f32>> {
        let mut out = Vec::new();
        self.push_into(input, &mut out)?;
        Ok(out)
    }

    pub fn push_into(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<()> {
        self.received = self.received.saturating_add(input.len() as u64);
        let Some(resampler) = self.resampler.as_mut() else {
            out.extend_from_slice(input);
            return Ok(());
        };
        self.pending.extend_from_slice(input);
        let mut used = 0;
        while self.pending.len().saturating_sub(used) >= resampler.input_frames_next() {
            let n = resampler.input_frames_next();
            process_chunk(
                resampler,
                &self.pending[used..used + n],
                None,
                self.from,
                &mut self.scratch,
            )?;
            used += n;
            let drop = self.skip.min(self.scratch.len());
            self.skip -= drop;
            self.emitted += (self.scratch.len() - drop) as u64;
            out.extend_from_slice(&self.scratch[drop..]);
        }
        self.pending.drain(..used);
        Ok(())
    }

    /// Flushes the filter; call once after the last push.
    pub fn finish(self) -> Result<Vec<f32>> {
        let mut out = Vec::new();
        self.finish_into(&mut out)?;
        Ok(out)
    }

    pub fn finish_into(mut self, out: &mut Vec<f32>) -> Result<()> {
        let Some(mut resampler) = self.resampler.take() else {
            return Ok(());
        };
        let expected = self
            .received
            .saturating_mul(SAMPLE_RATE as u64)
            .div_ceil(self.from as u64);
        while self.emitted < expected {
            process_chunk(
                &mut resampler,
                &self.pending,
                Some(self.pending.len()),
                self.from,
                &mut self.scratch,
            )?;
            self.pending.clear();
            let drop = self.skip.min(self.scratch.len());
            self.skip -= drop;
            let take = (self.scratch.len() - drop).min((expected - self.emitted) as usize);
            self.emitted += take as u64;
            out.extend_from_slice(&self.scratch[drop..drop + take]);
        }
        Ok(())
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
    buf: &mut Vec<f32>,
) -> Result<()> {
    let input = InterleavedSlice::new(chunk, 1, chunk.len()).map_err(|e| resample_err(from, &e))?;
    buf.resize(resampler.output_frames_max(), 0.0);
    let len = buf.len();
    let mut output = InterleavedSlice::new_mut(buf, 1, len).map_err(|e| resample_err(from, &e))?;
    let indexing = Indexing {
        partial_len: partial,
        ..Default::default()
    };
    let (_, n_out) = resampler
        .process_into_buffer(&input, &mut output, Some(&indexing))
        .map_err(|e| resample_err(from, &e))?;
    buf.truncate(n_out);
    Ok(())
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
            let estimated = frames
                .saturating_mul(u64::from(SAMPLE_RATE))
                .div_ceil(u64::from(rate))
                .min(MAX_INITIAL_RESERVE_SAMPLES as u64) as usize;
            let _ = out.try_reserve_exact(estimated);
        }
        if rate == SAMPLE_RATE {
            out.extend_from_slice(samples);
        } else {
            let stream = match &mut stream {
                Some(s) => s,
                None => stream.insert(StreamResampler::new(rate)?),
            };
            stream.push_into(samples, &mut out)?;
        }
        Ok(true)
    })?;
    if let Some(stream) = stream {
        stream.finish_into(&mut out)?;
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
    const MAX_WAV_SAMPLES: usize = ((u32::MAX - 36) / 2) as usize;
    let pcm = &pcm[..pcm.len().min(MAX_WAV_SAMPLES)];
    let data_len = u32::try_from(pcm.len().saturating_mul(2)).expect("bounded by MAX_WAV_SAMPLES");
    let riff_len = 36u32
        .checked_add(data_len)
        .expect("bounded by MAX_WAV_SAMPLES");
    let byte_rate = rate.saturating_mul(2);
    let mut out = Vec::with_capacity(WAV_HEADER_BYTES + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &sample in pcm {
        out.extend_from_slice(&pcm_i16(sample).to_le_bytes());
    }
    out
}

pub fn wav_bytes_16k(pcm: &[f32]) -> Vec<u8> {
    wav_bytes(pcm, SAMPLE_RATE)
}

/// Encode 16 kHz mono audio as FLAC with the same 16-bit quantization as WAV.
pub fn flac_bytes_16k(pcm: &[f32]) -> Option<Vec<u8>> {
    if pcm.is_empty() {
        return None;
    }
    let config = flacenc::config::Encoder::default().into_verified().ok()?;
    let samples: Vec<i32> = pcm
        .iter()
        .map(|&sample| i32::from(pcm_i16(sample)))
        .collect();
    let source = flacenc::source::MemSource::from_samples(&samples, 1, 16, SAMPLE_RATE as usize);
    let mut stream =
        flacenc::encode_with_fixed_block_size(&config, source, config.block_size).ok()?;
    // flacenc includes the short final frame in the minimum block size for fixed-block streams.
    stream
        .stream_info_mut()
        .set_block_sizes(config.block_size, config.block_size)
        .ok()?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).ok()?;
    Some(sink.into_inner())
}

fn pcm_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_flac_round_trips_the_same_pcm_as_wav_at_a_smaller_size() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/two_speakers.wav");
        let mut pcm = load_16k(&fixture).unwrap();
        assert!(pcm.iter().any(|sample| sample.abs() > 0.1));
        pcm.extend([-2.0, 2.0, f32::NAN]);
        let flac = flac_bytes_16k(&pcm).unwrap();
        let wav = wav_bytes_16k(&pcm);
        assert!(flac.starts_with(b"fLaC"));
        assert!(
            flac.len() * 4 < wav.len() * 3,
            "FLAC {} WAV {}",
            flac.len(),
            wav.len()
        );
        let dir = tempfile::tempdir().unwrap();
        let flac_path = dir.path().join("speech.flac");
        let wav_path = dir.path().join("speech.wav");
        std::fs::write(&flac_path, flac).unwrap();
        std::fs::write(&wav_path, wav).unwrap();
        let (decoded, rate) = decode_mono(&flac_path).unwrap();
        assert_eq!(rate, SAMPLE_RATE);
        assert_eq!(decoded, load_16k(&wav_path).unwrap());
    }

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

    #[test]
    fn resample_empty_and_decode_range_invalid_short_circuit_cleanly() {
        assert!(resample(&[], 48_000, SAMPLE_RATE).unwrap().is_empty());
        let missing = Path::new("/nonexistent/audio.wav");
        for (start, end) in [
            (f64::NAN, 1.0),
            (0.0, f64::NAN),
            (0.0, f64::INFINITY),
            (2.0, 1.0),
            (1.0, 1.0),
            (-2.0, 0.0),
            (-2.0, -1.0),
        ] {
            let (samples, rate) = decode_range_mono(missing, start, end).unwrap();
            assert!(samples.is_empty(), "{start}..{end}");
            assert_eq!(rate, SAMPLE_RATE);
        }
    }

    #[test]
    fn decode_range_mono_seeks_accurately_across_multi_second_flac_and_wav() {
        let dir = tempfile::tempdir().unwrap();
        let pcm = sine(SAMPLE_RATE, 5.0);
        let flac_path = dir.path().join("multi.flac");
        let wav_path = dir.path().join("multi.wav");
        std::fs::write(&flac_path, flac_bytes_16k(&pcm).unwrap()).unwrap();
        std::fs::write(&wav_path, wav_bytes(&pcm, SAMPLE_RATE)).unwrap();

        for path in [&flac_path, &wav_path] {
            let (full, full_rate) = decode_mono(path).unwrap();
            assert_eq!(full_rate, SAMPLE_RATE);
            for (start, end) in [
                (0.0, 1.0),
                (1.25, 2.75),
                (3.5, 4.8),
                (4.5, 6.0),
                (5.5, 6.5),
            ] {
                let (slice_pcm, rate) = decode_range_mono(path, start, end).unwrap();
                assert_eq!(rate, full_rate, "{}: {start}..{end}", path.display());
                let start_idx = ((start * f64::from(full_rate)) as usize).min(full.len());
                let end_idx = ((end * f64::from(full_rate)).ceil() as usize).min(full.len());
                assert_eq!(
                    slice_pcm,
                    &full[start_idx..end_idx],
                    "{}: {start}..{end}",
                    path.display()
                );
            }
        }
    }

    #[test]
    fn wav_bytes_avoids_u32_byte_rate_overflow() {
        let bytes = wav_bytes(&[0.0], u32::MAX);
        assert_eq!(bytes.len(), WAV_HEADER_BYTES + 2);
        assert_eq!(
            u32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            u32::MAX
        );
    }
}
