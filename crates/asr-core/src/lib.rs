//! Native speech-recognition core: ffmpeg decode -> Silero VAD -> GigaAM v3 (Russian) or
//! Parakeet v3 (English and other European languages) -> speaker turns -> voiceprints
//! (WeSpeaker) -> speaker clustering.

pub mod audio;
pub mod cluster;
pub mod embed;
pub mod gigaam;
pub mod models;
pub mod ortx;
pub mod parakeet;
pub mod turns;
pub mod vad;
pub mod voiceprint;

use anyhow::{bail, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use audio::SAMPLE_RATE;
use models::SpeechModel;

/// How strongly a listed word is favoured (in score units): a little to start one, more once
/// it is under way.
pub const HOTWORD_START_BOOST: f32 = 1.5;
pub const HOTWORD_CONTINUE_BOOST: f32 = 3.0;

/// Lines longer than this are cut at sentence ends into pieces of about the target length.
const MAX_LINE_SECONDS: f64 = 7.0;
const TARGET_LINE_SECONDS: f64 = 3.5;

/// One line of dialogue by one speaker.
#[derive(Debug, Clone)]
pub struct Turn {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// 0-based speaker index, numbered by first appearance.
    pub speaker: usize,
    /// Unit-length voiceprint of this line (absent for lines too short to fingerprint).
    pub embedding: Option<Vec<f32>>,
    /// Mean probability the recogniser gave this line's words (0..1); low = probably a guess.
    pub confidence: f32,
    /// The line's words with their own timing and confidence.
    pub words: Vec<turns::Word>,
}

enum Recognizer {
    Russian(gigaam::GigaAm),
    European(parakeet::Parakeet),
}

impl Recognizer {
    fn recognize(&mut self, wav: &[f32]) -> Result<gigaam::Recognition> {
        match self {
            Recognizer::Russian(model) => model.recognize(wav),
            Recognizer::European(model) => model.recognize(wav),
        }
    }
}

pub struct Engine {
    vad: vad::SileroVad,
    asr: Recognizer,
    embedder: embed::Embedder,
}

impl Engine {
    /// Words (names, jargon) to favour while recognising Russian speech. An empty list clears it.
    pub fn set_vocabulary(&mut self, words: &[String]) {
        self.set_vocabulary_with(words, HOTWORD_START_BOOST, HOTWORD_CONTINUE_BOOST);
    }

    /// Like [`Engine::set_vocabulary`] with explicit boosts (for tuning).
    pub fn set_vocabulary_with(&mut self, words: &[String], start_boost: f32, continue_boost: f32) {
        if let Recognizer::Russian(model) = &mut self.asr {
            model.set_hotwords(words, start_boost, continue_boost);
        }
    }

    pub fn load(model: SpeechModel, speech_dir: &Path, speaker_model: &Path) -> Result<Self> {
        let asr = match model {
            SpeechModel::Russian(_) => Recognizer::Russian(gigaam::GigaAm::load(speech_dir)?),
            SpeechModel::European => Recognizer::European(parakeet::Parakeet::load(speech_dir)?),
        };
        Ok(Self { vad: vad::SileroVad::new()?, asr, embedder: embed::Embedder::load(speaker_model)? })
    }

    /// Transcribes 16 kHz mono samples into speaker turns.
    ///
    /// `speakers`: number of distinct speakers to find (`None` = estimate). `on_progress`
    /// receives 0.0..=1.0; set `cancel` to abort.
    pub fn transcribe(
        &mut self,
        wav: &[f32],
        vad_options: &vad::VadOptions,
        speakers: Option<usize>,
        mut on_progress: impl FnMut(f32),
        cancel: &AtomicBool,
    ) -> Result<Vec<Turn>> {
        let check = || -> Result<()> {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            Ok(())
        };

        let spans = self.vad.segments(wav, vad_options)?;
        let total = spans.len().max(1) as f32;
        let mut raw: Vec<turns::RawTurn> = Vec::new();
        for (i, (start, end)) in spans.into_iter().enumerate() {
            check()?;
            let end = end.min(wav.len());
            let recognition = self.asr.recognize(&wav[start..end])?;
            let (from, to) = (start as f64 / SAMPLE_RATE as f64, end as f64 / SAMPLE_RATE as f64);
            let segment_turns = match self.asr {
                // GigaAM writes a dash at every change of speaker: use it to split the segment.
                Recognizer::Russian(_) => turns::split_segment(from, to, &recognition.tokens),
                Recognizer::European(_) => turns::whole_segment(from, to, &recognition.text, &recognition.tokens),
            };
            // Long monologues become sentence-sized lines so subtitles stay readable and timed.
            for turn in segment_turns {
                raw.extend(turns::split_long(turn, MAX_LINE_SECONDS, TARGET_LINE_SECONDS));
            }
            on_progress(0.85 * (i + 1) as f32 / total);
        }

        // Voiceprints.
        let mut embeddings: Vec<Option<Vec<f32>>> = Vec::with_capacity(raw.len());
        let count = raw.len().max(1) as f32;
        for (i, turn) in raw.iter().enumerate() {
            check()?;
            let from = (turn.start * SAMPLE_RATE as f64) as usize;
            let to = ((turn.end * SAMPLE_RATE as f64) as usize).min(wav.len());
            let slice = &wav[from.min(to)..to];
            embeddings.push(if slice.len() >= embed::MIN_SAMPLES {
                Some(self.embedder.embed(slice)?)
            } else {
                None
            });
            on_progress(0.85 + 0.14 * (i + 1) as f32 / count);
        }

        let infos: Vec<cluster::TurnInfo> = raw
            .iter()
            .zip(&embeddings)
            .map(|(turn, emb)| cluster::TurnInfo { embedding: emb.as_deref(), must_differ: turn.after_marker })
            .collect();
        let embedded = embeddings.iter().flatten().count();
        let k = speakers.filter(|&k| k > 0).unwrap_or_else(|| cluster::auto_speaker_count(embedded));
        let labels = cluster::assign_speakers(&infos, k);

        Ok(raw
            .into_iter()
            .zip(embeddings)
            .zip(labels)
            .map(|((turn, embedding), speaker)| Turn {
                start: turn.start,
                end: turn.end,
                text: turn.text,
                speaker,
                embedding,
                confidence: turn.confidence,
                words: turn.words,
            })
            .collect())
    }
}
