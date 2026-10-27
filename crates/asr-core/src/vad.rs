//! Silero VAD (ONNX) speech segmentation. Port of the reference `onnx-asr` implementation
//! (MIT, Ilya Stupakov) so results can be compared one-to-one against the Python prototype.

use anyhow::{Context, Result};
use ort::session::Session;
use ort::value::Tensor;
use crate::ortx::{env, OrtResultExt};

use crate::audio::SAMPLE_RATE;

const MODEL: &[u8] = include_bytes!("../assets/silero_vad.onnx");
const HOP: usize = 512;
const CTX: usize = 64;
const INF: i64 = 1_000_000_000_000_000;

#[derive(Debug, Clone)]
pub struct VadOptions {
    pub threshold: f32,
    pub neg_threshold: Option<f32>,
    pub min_speech_duration_ms: f64,
    pub max_speech_duration_s: f64,
    pub min_silence_duration_ms: f64,
    pub speech_pad_ms: f64,
}

impl Default for VadOptions {
    fn default() -> Self {
        Self {
            threshold: 0.5,
            neg_threshold: None,
            min_speech_duration_ms: 250.0,
            max_speech_duration_s: 20.0,
            min_silence_duration_ms: 100.0,
            speech_pad_ms: 30.0,
        }
    }
}

pub struct SileroVad {
    session: Session,
}

impl SileroVad {
    pub fn new() -> Result<Self> {
        let session = Session::builder(&env()?)
            .ort()?
            .with_intra_threads(1)
            .ort()?
            .commit_from_memory(MODEL)
            .ort()
            .context("loading the embedded VAD model")?;
        Ok(Self { session })
    }

    fn run_frame(&mut self, frame: &[f32], state: &mut [f32]) -> Result<f32> {
        let input = Tensor::from_array(([1usize, CTX + HOP], frame.to_vec())).ort()?;
        let st = Tensor::from_array(([2usize, 1, 128], state.to_vec())).ort()?;
        let sr = Tensor::from_array((Vec::<i64>::new(), vec![SAMPLE_RATE as i64])).ort()?;
        let outputs = self
            .session
            .run(ort::inputs!["input" => input, "state" => st, "sr" => sr])
            .ort()?;
        let (_, out) = outputs["output"].try_extract_tensor::<f32>().ort()?;
        let p = out[0];
        let (_, new_state) = outputs["stateN"].try_extract_tensor::<f32>().ort()?;
        state.copy_from_slice(new_state);
        Ok(p)
    }

    /// One speech probability per 512-sample hop.
    pub fn probabilities(&mut self, wav: &[f32]) -> Result<Vec<f32>> {
        let n = wav.len();
        let mut state = vec![0f32; 2 * 128];
        let mut probs = Vec::with_capacity(n / HOP + 2);

        let mut first = vec![0f32; CTX + HOP];
        let take = n.min(HOP);
        first[CTX..CTX + take].copy_from_slice(&wav[..take]);
        probs.push(self.run_frame(&first, &mut state)?);

        let mut start = HOP - CTX;
        while start + CTX + HOP <= n {
            probs.push(self.run_frame(&wav[start..start + CTX + HOP], &mut state)?);
            start += HOP;
        }

        let last = n % HOP;
        if last != 0 {
            let from = n.saturating_sub(last + CTX);
            let tail = &wav[from..];
            let mut frame = vec![0f32; CTX + HOP];
            frame[..tail.len()].copy_from_slice(tail);
            probs.push(self.run_frame(&frame, &mut state)?);
        }
        Ok(probs)
    }

    fn find_segments(probs: &[f32], opts: &VadOptions) -> Vec<(i64, i64)> {
        let neg = opts.neg_threshold.unwrap_or(opts.threshold - 0.15);
        let mut out = Vec::new();
        let (mut active, mut start) = (false, 0i64);
        for (i, p) in probs.iter().copied().chain(std::iter::once(0.0)).enumerate() {
            if !active && p >= opts.threshold {
                active = true;
                start = (i * HOP) as i64;
            } else if active && p < neg {
                active = false;
                out.push((start, (i * HOP) as i64));
            }
        }
        out
    }

    fn merge_segments(segments: &[(i64, i64)], wav_len: i64, opts: &VadOptions) -> Vec<(usize, usize)> {
        let sr = SAMPLE_RATE as f64;
        let speech_pad = (opts.speech_pad_ms * sr / 1000.0) as i64;
        let min_speech = (opts.min_speech_duration_ms * sr / 1000.0) as i64 - 2 * speech_pad;
        let max_speech = (opts.max_speech_duration_s * sr) as i64 - 2 * speech_pad;
        let min_silence = (opts.min_silence_duration_ms * sr / 1000.0) as i64 + 2 * speech_pad;

        let mut out = Vec::new();
        let (mut cur_start, mut cur_end) = (-INF, -INF);
        let sentinel = [(wav_len, wav_len), (INF, INF)];
        for &(mut start, end) in segments.iter().chain(sentinel.iter()) {
            if start - cur_end < min_silence && end - cur_start < max_speech {
                cur_end = end;
            } else {
                if cur_start < wav_len && cur_end > cur_start && cur_end - cur_start > min_speech {
                    out.push((
                        (cur_start - speech_pad).max(0) as usize,
                        (cur_end + speech_pad).min(wav_len) as usize,
                    ));
                }
                while end - start > max_speech {
                    out.push(((start - speech_pad).max(0) as usize, (start + max_speech + speech_pad) as usize));
                    start += max_speech;
                }
                cur_start = start;
                cur_end = end;
            }
        }
        out
    }

    /// Speech segments as (start_sample, end_sample).
    pub fn segments(&mut self, wav: &[f32], opts: &VadOptions) -> Result<Vec<(usize, usize)>> {
        let probs = self.probabilities(wav)?;
        let raw = Self::find_segments(&probs, opts);
        Ok(Self::merge_segments(&raw, wav.len() as i64, opts))
    }
}
