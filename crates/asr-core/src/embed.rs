//! Speaker embeddings: WeSpeaker ResNet34-LM (CC-BY-4.0) via ONNX Runtime.
//! The Kaldi-style filterbank front end is a small ONNX graph from `onnx-asr` (MIT).

use anyhow::{Context, Result};
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;

use crate::ortx::{env, OrtResultExt};

const FBANK_GRAPH: &[u8] = include_bytes!("../assets/wespeaker_fbank.onnx");
pub const EMBEDDING_DIM: usize = 256;
/// Shorter clips (under half a second) give unreliable voiceprints.
pub const MIN_SAMPLES: usize = 8_000;

pub struct Embedder {
    fbank: Session,
    model: Session,
}

impl Embedder {
    pub fn load(model_path: &Path) -> Result<Self> {
        let env = env()?;
        let fbank = Session::builder(&env)
            .ort()?
            .with_intra_threads(1)
            .ort()?
            .commit_from_memory(FBANK_GRAPH)
            .ort()?;
        let model = Session::builder(&env)
            .ort()?
            .with_intra_threads(2)
            .ort()?
            .commit_from_file(model_path)
            .ort()
            .with_context(|| format!("loading {}", model_path.display()))?;
        Ok(Self { fbank, model })
    }

    /// Unit-length voiceprint for the given 16 kHz mono samples.
    pub fn embed(&mut self, wav: &[f32]) -> Result<Vec<f32>> {
        let wave = Tensor::from_array(([1usize, wav.len()], wav.to_vec())).ort()?;
        let lens = Tensor::from_array(([1usize], vec![wav.len() as i64])).ort()?;
        let (frames, mut feats) = {
            let out = self
                .fbank
                .run(ort::inputs!["waveforms" => wave, "waveforms_lens" => lens])
                .ort()?;
            let (shape, data) = out["features"].try_extract_tensor::<f32>().ort()?;
            (shape[1] as usize, data.to_vec())
        };
        const BINS: usize = 80;
        // Cepstral mean normalisation over time, as the model was trained.
        for b in 0..BINS {
            let mean: f32 = (0..frames).map(|t| feats[t * BINS + b]).sum::<f32>() / frames as f32;
            for t in 0..frames {
                feats[t * BINS + b] -= mean;
            }
        }
        let input = Tensor::from_array(([1usize, frames, BINS], feats)).ort()?;
        let out = self.model.run(ort::inputs!["input_features" => input]).ort()?;
        let (_, emb) = out["last_hidden_state"].try_extract_tensor::<f32>().ort()?;
        let norm = emb.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        Ok(emb.iter().map(|x| x / norm).collect())
    }
}
