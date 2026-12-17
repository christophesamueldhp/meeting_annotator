use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
    SpeakerEmbeddingExtractorConfig,
};

use crate::config;
use crate::models::ModelStore;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    pub speaker: usize,
    pub start: f64,
    pub end: f64,
}

pub trait Diarizer: Send + Sync {
    /// Speaker turns in time order; `num_speakers` fixes the count when known.
    fn diarize(&self, pcm: &[f32], num_speakers: Option<usize>) -> Result<Vec<Turn>>;
    fn name(&self) -> String;
}

/// Renumber raw speaker ids to 0..n in order of first appearance.
pub fn remap_speakers(raw: &[(i32, f64, f64)]) -> Vec<Turn> {
    let mut sorted = raw.to_vec();
    sorted.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut ids: HashMap<i32, usize> = HashMap::new();
    sorted
        .iter()
        .map(|&(raw_id, start, end)| {
            let next = ids.len();
            Turn {
                speaker: *ids.entry(raw_id).or_insert(next),
                start,
                end,
            }
        })
        .collect()
}

/// Each turn of a speaker with less than `min_total_s` of total speech is reassigned to the
/// speaker of the temporally nearest turn of a large speaker (per turn, not per cluster), then
/// turns are renumbered. Returned unchanged if no speaker is large.
pub fn merge_small_speakers(turns: &[Turn], min_total_s: f64) -> Vec<Turn> {
    let mut total: HashMap<usize, f64> = HashMap::new();
    for t in turns {
        *total.entry(t.speaker).or_default() += t.end - t.start;
    }
    let is_large = |t: &Turn| total[&t.speaker] >= min_total_s;
    let large: Vec<&Turn> = turns.iter().filter(|t| is_large(t)).collect();
    if large.is_empty() {
        return turns.to_vec();
    }
    let gap = |a: &Turn, b: &Turn| (a.start - b.end).max(b.start - a.end).max(0.0);
    let reassigned: Vec<(i32, f64, f64)> = turns
        .iter()
        .map(|t| {
            let speaker = if is_large(t) {
                t.speaker
            } else {
                large
                    .iter()
                    .min_by(|a, b| gap(t, a).total_cmp(&gap(t, b)))
                    .map(|l| l.speaker)
                    .unwrap_or(t.speaker)
            };
            (speaker as i32, t.start, t.end)
        })
        .collect();
    remap_speakers(&reassigned)
}

/// pyannote segmentation-3.0 + speaker embeddings + FastClustering (sherpa-onnx).
pub struct SherpaDiarizer {
    segmentation: PathBuf,
    embedding: PathBuf,
    threads: i32,
    threshold: f32,
    min_cluster_s: f64,
    cached: Mutex<Option<(i32, OfflineSpeakerDiarization)>>,
}

impl SherpaDiarizer {
    /// The default models and settings, as the app and the CLI use them.
    pub fn from_store(store: &ModelStore) -> Result<Self> {
        Ok(Self::new(
            &store.path(config::SEGMENTATION_MODEL)?,
            &store.path(config::EMBEDDING_MODEL)?,
            config::default_threads(),
            config::DIAR_THRESHOLD,
            config::MIN_CLUSTER_SECONDS,
        ))
    }

    pub fn new(
        segmentation: &Path,
        embedding: &Path,
        threads: usize,
        threshold: f32,
        min_cluster_s: f64,
    ) -> Self {
        Self {
            segmentation: segmentation.to_path_buf(),
            embedding: embedding.to_path_buf(),
            threads: threads.clamp(1, i32::MAX as usize) as i32,
            threshold,
            min_cluster_s,
            cached: Mutex::new(None),
        }
    }

    fn config(&self, num_clusters: i32) -> OfflineSpeakerDiarizationConfig {
        OfflineSpeakerDiarizationConfig {
            segmentation: OfflineSpeakerSegmentationModelConfig {
                pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                    model: Some(self.segmentation.to_string_lossy().into_owned()),
                    ..Default::default()
                },
                num_threads: self.threads,
                ..Default::default()
            },
            embedding: SpeakerEmbeddingExtractorConfig {
                model: Some(self.embedding.to_string_lossy().into_owned()),
                num_threads: self.threads,
                ..Default::default()
            },
            clustering: FastClusteringConfig {
                num_clusters,
                threshold: self.threshold,
                ..Default::default()
            },
            min_duration_on: 0.3,
            min_duration_off: 0.5,
        }
    }

    fn build(&self, num_clusters: i32) -> Result<OfflineSpeakerDiarization> {
        OfflineSpeakerDiarization::create(&self.config(num_clusters)).ok_or_else(|| {
            Error::Diarization(format!(
                "cannot create diarizer (models: {}, {})",
                self.segmentation.display(),
                self.embedding.display()
            ))
        })
    }
}

impl Diarizer for SherpaDiarizer {
    fn diarize(&self, pcm: &[f32], num_speakers: Option<usize>) -> Result<Vec<Turn>> {
        let num_speakers = num_speakers.filter(|&n| n > 0);
        let clusters = num_speakers
            .map(|n| n.min(i32::MAX as usize) as i32)
            .unwrap_or(-1);
        let result = {
            let mut cached = self
                .cached
                .lock()
                .map_err(|_| Error::Diarization("diarizer lock poisoned".into()))?;
            let (count, diarizer) = match cached.as_mut() {
                Some(pair) => pair,
                None => cached.insert((clusters, self.build(clusters)?)),
            };
            if *count != clusters {
                diarizer.set_config(&self.config(clusters));
                *count = clusters;
            }
            diarizer
                .process(pcm)
                .ok_or_else(|| Error::Diarization("processing failed".into()))?
        };
        let raw: Vec<(i32, f64, f64)> = result
            .sort_by_start_time()
            .into_iter()
            .map(|s| (s.speaker, s.start as f64, s.end as f64))
            .collect();
        let turns = remap_speakers(&raw);
        Ok(if num_speakers.is_some() {
            turns
        } else {
            merge_small_speakers(&turns, self.min_cluster_s)
        })
    }

    fn name(&self) -> String {
        format!(
            "sherpa:pyannote-seg-3.0+campplus(threshold={})",
            self.threshold
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(speaker: usize, start: f64, end: f64) -> Turn {
        Turn {
            speaker,
            start,
            end,
        }
    }

    #[test]
    fn remap_orders_speakers_by_first_appearance() {
        let turns = remap_speakers(&[(24, 5.0, 6.0), (23, 0.0, 1.0), (24, 2.0, 3.0)]);
        assert_eq!(turns, vec![t(0, 0.0, 1.0), t(1, 2.0, 3.0), t(1, 5.0, 6.0)]);
    }

    #[test]
    fn small_speakers_merge_into_nearest_large_speaker() {
        let turns = vec![t(0, 0.0, 10.0), t(1, 10.5, 11.0), t(2, 20.0, 30.0)];
        assert_eq!(
            merge_small_speakers(&turns, 5.0),
            vec![t(0, 0.0, 10.0), t(0, 10.5, 11.0), t(1, 20.0, 30.0)]
        );
    }

    #[test]
    fn merge_is_a_no_op_without_large_speakers() {
        let turns = vec![t(0, 0.0, 1.0), t(1, 2.0, 3.0)];
        assert_eq!(merge_small_speakers(&turns, 5.0), turns);
    }

    #[test]
    fn sherpa_diarizer_clamps_threads_to_positive_i32() {
        let zero = SherpaDiarizer::new(Path::new("seg.onnx"), Path::new("emb.onnx"), 0, 0.9, 5.0);
        assert_eq!(zero.threads, 1);
        let huge = SherpaDiarizer::new(
            Path::new("seg.onnx"),
            Path::new("emb.onnx"),
            usize::MAX,
            0.9,
            5.0,
        );
        assert_eq!(huge.threads, i32::MAX);
    }
}
