//! Acoustic echo cancellation of the microphone track, with the system-audio track as the
//! far-end reference (spec 2026-10-03-echo-cancellation-design.md).

use sonora::config::{
    AdaptiveDigital, EchoCanceller, GainController2, HighPassFilter, NoiseSuppression,
    TransparentModeType,
};
use sonora::{AudioProcessing, Config, StreamConfig};

use crate::audio::SAMPLE_RATE;
use crate::pipeline::CancelToken;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EchoCancel {
    Off,
    /// Echo cancellation and high-pass filter.
    Aec,
    /// `Aec` plus noise suppression and automatic gain control.
    Full,
}

/// 10 ms, the frame size of WebRTC audio processing.
const FRAME: usize = SAMPLE_RATE as usize / 100;
/// About 10 s of audio between cancellation checks.
const CANCEL_CHECK_FRAMES: usize = 1_000;

/// Removes the far-end signal `reference` from `mic`. Both are 16 kHz mono of equal length;
/// a final partial frame passes through unchanged.
pub fn cancel_echo(
    mic: &[f32],
    reference: &[f32],
    mode: EchoCancel,
    cancel: &CancelToken,
) -> Result<Vec<f32>> {
    let mut out = mic.to_vec();
    if mode == EchoCancel::Off {
        return Ok(out);
    }
    let full = mode == EchoCancel::Full;
    let config = Config {
        high_pass_filter: Some(HighPassFilter::default()),
        // The HMM detector notices within ~2 s that no echo reaches the mic (headphones); the
        // default counter-based one suppresses the owner by ~20 dB for the first 5-10 s.
        echo_canceller: Some(EchoCanceller {
            transparent_mode: TransparentModeType::Hmm,
            ..Default::default()
        }),
        noise_suppression: full.then(NoiseSuppression::default),
        gain_controller2: full.then(|| GainController2 {
            adaptive_digital: Some(AdaptiveDigital::default()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let stream = StreamConfig::new(SAMPLE_RATE, 1);
    let mut apm = AudioProcessing::builder()
        .config(config)
        .capture_config(stream)
        .render_config(stream)
        .build();
    let mut render_out = [0.0f32; FRAME];
    let frames = out.as_chunks_mut::<FRAME>().0.iter_mut();
    for (i, (frame, far)) in frames.zip(reference.as_chunks::<FRAME>().0).enumerate() {
        if i % CANCEL_CHECK_FRAMES == 0 {
            cancel.check()?;
        }
        apm.process_render_f32(&[far], &mut [&mut render_out])
            .map_err(aec_error)?;
        let near = *frame;
        apm.process_capture_f32(&[&near], &mut [&mut frame[..]])
            .map_err(aec_error)?;
    }
    Ok(out)
}

fn aec_error(e: sonora::Error) -> Error {
    Error::Audio(format!("echo cancellation: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: usize = 16_000;

    /// Deterministic white noise (xorshift), so the tests need no `rand`.
    fn noise(seed: u32, len: usize, gain: f32) -> Vec<f32> {
        let mut x = seed;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * gain
            })
            .collect()
    }

    fn db(a: &[f32]) -> f32 {
        10.0 * (a.iter().map(|s| s * s).sum::<f32>() / a.len() as f32).log10()
    }

    #[test]
    fn cancels_a_delayed_echo_and_keeps_the_owner() {
        // 0-6 s: only the far end plays; its echo reaches the mic 40 ms later at 30 %.
        // 6-9 s: only the owner talks.
        let mut reference = noise(1, 9 * S, 0.3);
        reference[6 * S..].fill(0.0);
        let mut owner = noise(2, 9 * S, 0.1);
        owner[..6 * S].fill(0.0);
        let delay = 640;
        let mic: Vec<f32> = (0..9 * S)
            .map(|i| {
                owner[i]
                    + if i >= delay {
                        0.3 * reference[i - delay]
                    } else {
                        0.0
                    }
            })
            .collect();
        let out = cancel_echo(&mic, &reference, EchoCancel::Aec, &CancelToken::default()).unwrap();
        assert_eq!(out.len(), mic.len());
        let echo_drop = db(&mic[3 * S..6 * S]) - db(&out[3 * S..6 * S]);
        assert!(echo_drop >= 15.0, "echo reduced by only {echo_drop:.1} dB");
        let owner_change = (db(&mic[7 * S..9 * S]) - db(&out[7 * S..9 * S])).abs();
        assert!(
            owner_change < 1.0,
            "owner speech changed by {owner_change:.1} dB"
        );
    }

    #[test]
    fn leaves_the_mic_alone_when_the_reference_never_reaches_it() {
        // Headphones: the far end plays but never reaches the mic.
        let mic = noise(3, 6 * S, 0.1);
        let reference = noise(4, 6 * S, 0.3);
        let out = cancel_echo(&mic, &reference, EchoCancel::Aec, &CancelToken::default()).unwrap();
        let change = (db(&mic[2 * S..]) - db(&out[2 * S..])).abs();
        assert!(change < 1.0, "mic changed by {change:.1} dB");
    }

    #[test]
    fn off_returns_the_input_and_a_partial_last_frame_passes_through() {
        let mic = noise(5, S + 37, 0.1);
        let reference = noise(6, S + 37, 0.3);
        let off = cancel_echo(&mic, &reference, EchoCancel::Off, &CancelToken::default()).unwrap();
        assert_eq!(off, mic);
        let out = cancel_echo(&mic, &reference, EchoCancel::Aec, &CancelToken::default()).unwrap();
        assert_eq!(out.len(), mic.len());
        assert_eq!(out[S..], mic[S..]);
        assert_ne!(out[..S], mic[..S]);
        let full =
            cancel_echo(&mic, &reference, EchoCancel::Full, &CancelToken::default()).unwrap();
        assert_eq!(full.len(), mic.len());
        assert!(full.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn stops_when_cancelled() {
        let cancel = CancelToken::default();
        cancel.cancel();
        let pcm = vec![0.0; S];
        assert!(matches!(
            cancel_echo(&pcm, &pcm, EchoCancel::Aec, &cancel),
            Err(Error::Cancelled)
        ));
    }
}
