//! GigaAM v3 (end-to-end RNN-T) via ONNX Runtime. Port of the reference `onnx-asr`
//! implementation (MIT, Ilya Stupakov): same graphs, same greedy transducer decoding.

use anyhow::{bail, Context, Result};
use ort::session::Session;
use ort::value::Tensor;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::ortx::{env, OrtResultExt};

const FEATURE_GRAPH: &[u8] = include_bytes!("../assets/gigaam_v3.onnx");
const ENC_DIM: usize = 768;
const PRED_DIM: usize = 320;
const MAX_TOKENS_PER_STEP: usize = 3;

pub const ENCODER_FILE: &str = "v3_e2e_rnnt_encoder.onnx";
pub const DECODER_FILE: &str = "v3_e2e_rnnt_decoder.onnx";
pub const JOINT_FILE: &str = "v3_e2e_rnnt_joint.onnx";
pub const VOCAB_FILE: &str = "v3_e2e_rnnt_vocab.txt";

/// One emitted vocabulary piece and when (seconds from the segment start) the model produced it.
#[derive(Debug, Clone)]
pub struct Token {
    /// Vocabulary piece; a leading space marks the start of a word.
    pub text: String,
    pub time: f32,
    /// Probability the model assigned to this piece when it emitted it (0..1).
    pub prob: f32,
}

#[derive(Debug, Clone)]
pub struct Recognition {
    pub text: String,
    pub tokens: Vec<Token>,
}

/// Seconds per encoder frame (10 ms feature hop x 4x subsampling).
const FRAME_SECONDS: f32 = 0.04;

/// Softmax probability of `token` among `logits`.
pub fn probability_of(logits: &[f32], token: usize) -> f32 {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let total: f32 = logits.iter().map(|l| (l - max).exp()).sum();
    (logits[token] - max).exp() / total
}

/// Joins vocabulary pieces into text: no leading space, and a space only before a word character.
pub fn detokenize(pieces: &[&str]) -> String {
    let joined: String = pieces.concat();
    let chars: Vec<char> = joined.chars().collect();
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut out = String::with_capacity(joined.len());
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_whitespace() {
            if i > 0 && chars.get(i + 1).is_some_and(|&n| is_word(n)) {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// A list of words (character names, jargon) the recogniser should favour while decoding.
///
/// While a word is being spoken, any piece that keeps the partial word a prefix of a listed
/// word gets a small boost to its score, so a name the model half-recognises is finished
/// correctly. It only tips close calls: the probabilities reported to the user are unboosted.
struct Hotwords {
    /// Every non-empty lowercase prefix of every listed word.
    prefixes: HashSet<String>,
    /// Boost for a piece that starts a listed word / continues one already started.
    start_boost: f32,
    continue_boost: f32,
    /// partial word -> (piece id, boost) for every piece that keeps it a prefix.
    cache: HashMap<String, Vec<(usize, f32)>>,
}

impl Hotwords {
    fn boosts_for(&mut self, partial: &str, vocab: &[String], blank: usize) -> &[(usize, f32)] {
        if !self.cache.contains_key(partial) {
            let mut eligible = Vec::new();
            for (id, piece) in vocab.iter().enumerate() {
                if id == blank || piece.starts_with('<') {
                    continue;
                }
                let lower = piece.to_lowercase();
                let candidate = if lower.starts_with(' ') {
                    // A piece that opens a new word: judge it on its own.
                    lower.trim_start().to_string()
                } else if partial.is_empty() {
                    continue;
                } else {
                    format!("{partial}{lower}")
                };
                if candidate.is_empty() || !self.prefixes.contains(&candidate) {
                    continue;
                }
                let boost = if lower.starts_with(' ') { self.start_boost } else { self.continue_boost };
                eligible.push((id, boost));
            }
            self.cache.insert(partial.to_string(), eligible);
        }
        &self.cache[partial]
    }
}

pub struct GigaAm {
    features: Session,
    encoder: Session,
    decoder: Session,
    joint: Session,
    vocab: Vec<String>,
    blank: usize,
    hot: Option<Hotwords>,
}

type DecoderStep = (Vec<f32>, Vec<f32>, Vec<f32>);

impl GigaAm {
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
        let joint = load(JOINT_FILE, Some(1))?;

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
        Ok(Self { features, encoder, decoder, joint, vocab, blank, hot: None })
    }

    /// Words to favour from now on (empty list = none). Names are matched case-insensitively.
    pub fn set_hotwords(&mut self, words: &[String], start_boost: f32, continue_boost: f32) {
        let mut prefixes = HashSet::new();
        for word in words {
            let chars: Vec<char> = word.trim().to_lowercase().chars().collect();
            for end in 1..=chars.len() {
                prefixes.insert(chars[..end].iter().collect::<String>());
            }
        }
        self.hot = if prefixes.is_empty() {
            None
        } else {
            Some(Hotwords { prefixes, start_boost, continue_boost, cache: HashMap::new() })
        };
    }

    fn run_decoder(&mut self, prev: usize, h: &[f32], c: &[f32]) -> Result<DecoderStep> {
        let x = Tensor::from_array(([1usize, 1], vec![prev as i64])).ort()?;
        let h = Tensor::from_array(([1usize, 1, PRED_DIM], h.to_vec())).ort()?;
        let c = Tensor::from_array(([1usize, 1, PRED_DIM], c.to_vec())).ort()?;
        let out = self.decoder.run(ort::inputs!["x" => x, "h.1" => h, "c.1" => c]).ort()?;
        let (_, dec) = out["dec"].try_extract_tensor::<f32>().ort()?;
        let (_, h1) = out["h"].try_extract_tensor::<f32>().ort()?;
        let (_, c1) = out["c"].try_extract_tensor::<f32>().ort()?;
        Ok((dec.to_vec(), h1.to_vec(), c1.to_vec()))
    }

    fn run_joint(&mut self, enc: Vec<f32>, dec: &[f32]) -> Result<Vec<f32>> {
        let enc = Tensor::from_array(([1usize, ENC_DIM, 1], enc)).ort()?;
        let dec = Tensor::from_array(([1usize, PRED_DIM, 1], dec.to_vec())).ort()?;
        let out = self.joint.run(ort::inputs!["enc" => enc, "dec" => dec]).ort()?;
        let (_, logits) = out["joint"].try_extract_tensor::<f32>().ort()?;
        Ok(logits.to_vec())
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
            let audio = Tensor::from_array(([1usize, 64, feat_frames], feat_data)).ort()?;
            let length = Tensor::from_array(([1usize], vec![feat_len])).ort()?;
            let out = self
                .encoder
                .run(ort::inputs!["audio_signal" => audio, "length" => length])
                .ort()?;
            let (shape, data) = out["encoded"].try_extract_tensor::<f32>().ort()?;
            let (_, lens) = out["encoded_len"].try_extract_tensor::<i32>().ort()?;
            (shape[2] as usize, lens[0] as usize, data.to_vec())
        };
        if enc_len > enc_frames {
            bail!("encoder returned inconsistent lengths");
        }

        let mut tokens: Vec<usize> = Vec::new();
        let mut frames_at: Vec<usize> = Vec::new();
        let mut probs: Vec<f32> = Vec::new();
        let mut h = vec![0f32; PRED_DIM];
        let mut c = vec![0f32; PRED_DIM];
        let mut cached: Option<DecoderStep> = None;
        let (mut t, mut emitted) = (0usize, 0usize);
        let mut partial = String::new(); // lowercase text of the word being spoken so far

        while t < enc_len {
            let step = match cached.take() {
                Some(step) => step,
                None => self.run_decoder(tokens.last().copied().unwrap_or(self.blank), &h, &c)?,
            };
            let frame: Vec<f32> = (0..ENC_DIM).map(|d| enc_data[d * enc_frames + t]).collect();
            let logits = self.run_joint(frame, &step.0)?;
            let mut scores = logits.clone();
            if let Some(hot) = self.hot.as_mut() {
                for &(id, boost) in hot.boosts_for(&partial, &self.vocab, self.blank) {
                    scores[id] += boost;
                }
            }
            let token = scores
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| i)
                .unwrap_or(self.blank);

            if token != self.blank {
                tokens.push(token);
                frames_at.push(t);
                probs.push(probability_of(&logits, token));
                if let Some(piece) = self.vocab.get(token) {
                    let lower = piece.to_lowercase();
                    if lower.starts_with(' ') {
                        partial = lower.trim_start().to_string();
                    } else if lower.chars().all(|c| !c.is_alphanumeric()) {
                        partial.clear();
                    } else {
                        partial.push_str(&lower);
                    }
                }
                h = step.1;
                c = step.2;
                emitted += 1;
            } else {
                cached = Some(step);
            }
            if token == self.blank || emitted == MAX_TOKENS_PER_STEP {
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
