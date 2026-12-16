
use anyhow::{Context, Result};
use asr_core::{
    audio,
    models::{self, Quality, SpeechModel},
    vad::VadOptions,
    Engine,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

use crate::{JobEvent, Utterance, UtteranceWord};

const HALLUCINATION_CONFIDENCE: f32 = 0.65;

type LoadedEngine = Option<(SpeechModel, Engine)>;

pub struct JobState {
    cancel: Arc<AtomicBool>,
    // Kept between jobs so a batch doesn't pay the ~2s model load for every file.
    engine: Arc<Mutex<LoadedEngine>>,
}

impl Default for JobState {
    fn default() -> Self {
        Self {
            cancel: Arc::new(AtomicBool::new(false)),
            engine: Arc::new(Mutex::new(None)),
        }
    }
}

pub fn ffmpeg_path() -> PathBuf {
    let name = if cfg!(windows) { "transcriber-ffmpeg.exe" } else { "transcriber-ffmpeg" };
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .filter(|path| path.exists())
        .unwrap_or_else(|| PathBuf::from("ffmpeg"))
}

fn status(app: &AppHandle, pct: u32, message: impl Into<String>) {
    let _ = app.emit("job-event", JobEvent::Status { pct, message: message.into() });
}

fn run_job(
    app: &AppHandle,
    audio_path: &str,
    speech: SpeechModel,
    speakers: Option<usize>,
    vocabulary: &[String],
    cancel: &AtomicBool,
    engine: &Mutex<LoadedEngine>,
) -> Result<Vec<Utterance>> {
    status(app, 5, "Decoding audio...");
    let wav = audio::decode_to_16k_mono(&ffmpeg_path(), Path::new(audio_path))?;
    if cancel.load(Ordering::Relaxed) {
        anyhow::bail!("cancelled");
    }

    let root = app.path().app_data_dir().context("no app data directory")?.join("models");
    if !models::is_installed(&root, speech) {
        status(app, 10, "Downloading speech models...");
        models::ensure(
            &root,
            speech,
            |p| {
                let pct = p.downloaded * 100 / p.total.max(1);
                status(
                    app,
                    10,
                    format!(
                        "Downloading speech models... {pct}% ({:.0} / {:.0} MB)",
                        p.downloaded as f64 / 1e6,
                        p.total as f64 / 1e6
                    ),
                );
            },
            cancel,
        )?;
    }

    status(app, 15, "Loading speech models...");
    let mut loaded = engine.lock().map_err(|_| anyhow::anyhow!("engine state poisoned"))?;
    if loaded.as_ref().map(|(m, _)| *m != speech).unwrap_or(true) {
        // Drop the old model first so two large models are never resident together.
        *loaded = None;
        *loaded = Some((
            speech,
            Engine::load(speech, &models::model_dir(&root, speech), &models::speaker_model_path(&root))?,
        ));
    }
    let (_, engine) = loaded.as_mut().context("engine missing")?;
    // Set on every job (an empty list clears it) since the engine is reused between jobs.
    engine.set_vocabulary(vocabulary);

    status(app, 20, "Transcribing...");
    let turns = engine.transcribe(
        &wav,
        &VadOptions::default(),
        speakers,
        |fraction| {
            let pct = (fraction * 100.0) as u32;
            let label = if fraction < 0.85 { "Transcribing" } else { "Identifying speakers" };
            status(app, 20 + (fraction * 70.0) as u32, format!("{label}... {pct}%"));
        },
        cancel,
    )?;

    let looks_invented =
        |t: &asr_core::Turn| t.text.split_whitespace().count() <= 2 && t.confidence < HALLUCINATION_CONFIDENCE;

    // Speakers whose voice is in the library get their saved name; the rest are numbered.
    let known = crate::speaker_library::name_speakers(
        &app.path().app_data_dir().context("no app data directory")?.join("speakers.db"),
        &turns,
    );
    let label = |speaker: usize| {
        known.get(speaker).cloned().flatten().unwrap_or_else(|| format!("Speaker {}", speaker + 1))
    };

    Ok(turns
        .into_iter()
        .filter(|t| !t.text.trim().is_empty() && !looks_invented(t))
        .map(|t| Utterance {
            speaker: label(t.speaker),
            text: t.text.trim().to_string(),
            start: t.start,
            end: t.end,
            // Three decimals keeps history files small; cosine similarity doesn't need more.
            emb: t.embedding.map(|e| e.iter().map(|x| (x * 1000.0).round() / 1000.0).collect()),
            conf: Some((t.confidence * 100.0).round() / 100.0),
            words: t
                .words
                .into_iter()
                .map(|w| UtteranceWord {
                    w: w.text,
                    s: (w.start * 100.0).round() / 100.0,
                    e: (w.end * 100.0).round() / 100.0,
                    p: (w.prob * 100.0).round() / 100.0,
                })
                .collect(),
        })
        .collect())
}

#[tauri::command]
pub async fn run_transcribe(
    app: AppHandle,
    state: tauri::State<'_, JobState>,
    audio: String,
    model: String,
    language: String,
    // Number of speakers to look for; 0 or missing = estimate automatically.
    speakers: Option<usize>,
    // Names and terms to favour (Russian engine only).
    vocabulary: Option<Vec<String>>,
) -> Result<(), String> {
    let cancel = state.cancel.clone();
    let engine = state.engine.clone();
    cancel.store(false, Ordering::SeqCst);
    let speech = if language == "ru" {
        SpeechModel::Russian(if model == "maximum" { Quality::Maximum } else { Quality::Standard })
    } else {
        SpeechModel::European
    };

    // Keep the command alive until the worker finishes. Apart from making errors observable,
    // this is important for the queue: cancelling one job must finish before the next job starts,
    // otherwise both jobs can race over the shared engine and cancellation flag.
    let worker_app = app.clone();
    let worker_cancel = cancel.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_job(
                &worker_app,
                &audio,
                speech,
                speakers.filter(|&n| n > 0),
                &vocabulary.unwrap_or_default(),
                &worker_cancel,
                &engine,
            )
        }))
    })
    .await;

    let event = match result {
        Ok(Ok(Ok(utterances))) => Some(JobEvent::Utterances { pct: 100, data: utterances }),
        // The UI marks a cancelled job itself, so cancellation stays quiet.
        Ok(Ok(Err(_))) if cancel.load(Ordering::Relaxed) => None,
        Ok(Ok(Err(err))) => Some(JobEvent::Error { message: format!("{err:#}") }),
        // A panic payload is intentionally not exposed to the user; the join error is also
        // converted to the same stable message below.
        Ok(Err(_)) => Some(JobEvent::Error {
            message: "The speech engine crashed unexpectedly. Please try again.".to_string(),
        }),
        Err(_) => Some(JobEvent::Error {
            message: "The speech engine crashed unexpectedly. Please try again.".to_string(),
        }),
    };
    if let Some(event) = event {
        let _ = app.emit("job-event", event);
    }
    Ok(())
}

#[tauri::command]
pub fn cancel_job(state: tauri::State<'_, JobState>) {
    state.cancel.store(true, Ordering::SeqCst);
}
