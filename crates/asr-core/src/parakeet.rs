//! NVIDIA Parakeet TDT 0.6B v3 (25 European languages, with punctuation and capitalisation)
//! via ONNX Runtime. Port of the reference `onnx-asr` implementation (MIT, Ilya Stupakov):
//! same graphs, same greedy token-and-duration-transducer decoding.

use anyhow::{bail, Context, Result};
use ort::session::Session;
use ort::value::Tensor;
use std::fs;
use std::path::Path;

use crate::gigaam::{detokenize, probability_of, Recognition, Token};
use crate::ortx::{env, OrtResultExt};

const FEATURE_GRAPH: &[u8] = include_bytes!("../assets/nemo128.onnx");
const FEATURES: usize = 128;
const ENC_DIM: usize = 1024;
const STATE_DIM: usize = 640;
const STATE_LAYERS: usize = 2;
const MAX_TOKENS_PER_STEP: usize = 10;
/// Seconds per encoder frame (10 ms feature hop x 8x subsampling).
const FRAME_SECONDS: f32 = 0.08;

pub const ENCODER_FILE: &str = "encoder-model.onnx";
pub const DECODER_FILE: &str = "decoder_joint-model.onnx";
pub const VOCAB_FILE: &str = "vocab.txt";

pub struct Parakeet {
    features: Session,
    encoder: Session,
    decoder: Session,
    vocab: Vec<String>,
    blank: usize,
}

struct Step {
    /// Token logits followed by the duration logits.
    logits: Vec<f32>,
    h: Vec<f32>,
    c: Vec<f32>,
}

fn argmax(values: &[f32]) -> usize {
    values.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i).unwrap_or(0)
}

impl Parakeet {
    pub fn load(dir: &Path) -> Result<Self> {
        let env = env()?;
        let load = |file: &str, threads: Option<usize>| -> Result<Session> {
            let path = dir.join(file);
            let mut builder = Session::builder(&env).ort()?;
            if let Some(n) = threads {
                builder = builder.with_intra_threads(n).ort()?;
            }
            builder
                .commit_from_file(&path)
                .ort()
                .with_context(|| format!("loading {}", path.display()))
        };
        let features = Session::builder(&env)
            .ort()?
            .with_intra_threads(1)
            .ort()?
            .commit_from_memory(FEATURE_GRAPH)
            .ort()?;
        let encoder = load(ENCODER_FILE, None)?;
        let decoder = load(DECODER_FILE, Some(1))?;

        let vocab_text = fs::read_to_string(dir.join(VOCAB_FILE)).context("reading vocabulary")?;
        let mut vocab: Vec<String> = Vec::new();
        let mut blank = None;
        for line in vocab_text.lines() {
            let line = line.trim_end_matches(['\r', '\n']);
            let (token, id) = line.rsplit_once(' ').context("malformed vocabulary line")?;
            let id: usize = id.parse().context("malformed vocabulary id")?;
            if vocab.len() <= id {
                vocab.resize(id + 1, String::new());
            }
            vocab[id] = token.replace('\u{2581}', " ");
            if token == "<blk>" {
                blank = Some(id);
            }
        }
        let blank = blank.context("vocabulary has no <blk> token")?;
        Ok(Self { features, encoder, decoder, vocab, blank })
    }

    fn run_step(&mut self, frame: &[f32], prev: usize, h: &[f32], c: &[f32]) -> Result<Step> {
        let enc = Tensor::from_array(([1usize, ENC_DIM, 1], frame.to_vec())).ort()?;
        let targets = Tensor::from_array(([1usize, 1], vec![prev as i32])).ort()?;
        let target_len = Tensor::from_array(([1usize], vec![1i32])).ort()?;
        let h = Tensor::from_array(([STATE_LAYERS, 1usize, STATE_DIM], h.to_vec())).ort()?;
        let c = Tensor::from_array(([STATE_LAYERS, 1usize, STATE_DIM], c.to_vec())).ort()?;
        let out = self
            .decoder
            .run(ort::inputs![
                "encoder_outputs" => enc,
                "targets" => targets,
                "target_length" => target_len,
                "input_states_1" => h,
                "input_states_2" => c
            ])
            .ort()?;
        let (_, logits) = out["outputs"].try_extract_tensor::<f32>().ort()?;
        let (_, h1) = out["output_states_1"].try_extract_tensor::<f32>().ort()?;
        let (_, c1) = out["output_states_2"].try_extract_tensor::<f32>().ort()?;
        Ok(Step { logits: logits.to_vec(), h: h1.to_vec(), c: c1.to_vec() })
    }

    /// Transcribes one speech segment (16 kHz mono f32, up to ~20-30 s).
    pub fn recognize(&mut self, wav: &[f32]) -> Result<Recognition> {
        if wav.is_empty() {
            return Ok(Recognition { text: String::new(), tokens: Vec::new() });
        }

        let wave = Tensor::from_array(([1usize, wav.len()], wav.to_vec())).ort()?;
        let wave_len = Tensor::from_array(([1usize], vec![wav.len() as i64])).ort()?;
        let (feat_frames, feat_data, feat_len) = {
            let out = self
                .features
                .run(ort::inputs!["waveforms" => wave, "waveforms_lens" => wave_len])
                .ort()?;
            let (shape, data) = out["features"].try_extract_tensor::<f32>().ort()?;
            let (_, lens) = out["features_lens"].try_extract_tensor::<i64>().ort()?;
            (shape[2] as usize, data.to_vec(), lens[0])
        };

        let (enc_frames, enc_len, enc_data) = {
            let audio = Tensor::from_array(([1usize, FEATURES, feat_frames], feat_data)).ort()?;
            let length = Tensor::from_array(([1usize], vec![feat_len])).ort()?;
            let out = self
                .encoder
                .run(ort::inputs!["audio_signal" => audio, "length" => length])
                .ort()?;
            let (shape, data) = out["outputs"].try_extract_tensor::<f32>().ort()?;
            let (_, lens) = out["encoded_lengths"].try_extract_tensor::<i64>().ort()?;
            (shape[2] as usize, lens[0] as usize, data.to_vec())
        };
        if enc_len > enc_frames {
            bail!("encoder returned inconsistent lengths");
        }

        let vocab_size = self.vocab.len();
        let mut tokens: Vec<usize> = Vec::new();
        let mut frames_at: Vec<usize> = Vec::new();
        let mut probs: Vec<f32> = Vec::new();
        let mut h = vec![0f32; STATE_LAYERS * STATE_DIM];
        let mut c = vec![0f32; STATE_LAYERS * STATE_DIM];
        let (mut t, mut emitted) = (0usize, 0usize);

        while t < enc_len {
            let frame: Vec<f32> = (0..ENC_DIM).map(|d| enc_data[d * enc_frames + t]).collect();
            let step = self.run_step(&frame, tokens.last().copied().unwrap_or(self.blank), &h, &c)?;
            if step.logits.len() < vocab_size {
                bail!("decoder output is smaller than the vocabulary");
            }
            let token = argmax(&step.logits[..vocab_size]);
            let duration = argmax(&step.logits[vocab_size..]);

            if token != self.blank {
                tokens.push(token);
                frames_at.push(t);
                probs.push(probability_of(&step.logits[..vocab_size], token));
                h = step.h;
                c = step.c;
                emitted += 1;
            }
            if duration > 0 {
                t += duration;
                emitted = 0;
            } else if token == self.blank || emitted == MAX_TOKENS_PER_STEP {
                t += 1;
                emitted = 0;
            }
        }

        let pieces: Vec<&str> = tokens.iter().filter_map(|&i| self.vocab.get(i)).map(String::as_str).collect();
        let text = detokenize(&pieces);
        let tokens = tokens
            .iter()
            .zip(frames_at.iter().zip(&probs))
            .filter_map(|(&id, (&frame, &prob))| {
                self.vocab
                    .get(id)
                    .map(|piece| Token { text: piece.clone(), time: frame as f32 * FRAME_SECONDS, prob })
            })
            .collect();
        Ok(Recognition { text, tokens })
    }
}
