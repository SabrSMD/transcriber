//! Development CLI: transcribe <ffmpeg> <speech_model_dir> <speaker_model.onnx> <audio-or-video> [speakers]
use asr_core::{audio, gigaam, models::{Quality, SpeechModel}, vad::VadOptions, Engine};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn ts(x: f64) -> String {
    let m = (x / 60.0).floor();
    format!("{}:{:05.2}", m as i64, x - m * 60.0)
}

// Experiment knobs: VAD_THRESHOLD, VAD_MIN_SPEECH_MS, VAD_PAD_MS, VAD_MIN_SILENCE_MS.
fn vad_options() -> VadOptions {
    let env = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<f64>().ok());
    let mut o = VadOptions::default();
    if let Some(v) = env("VAD_THRESHOLD") { o.threshold = v as f32; }
    if let Some(v) = env("VAD_MIN_SPEECH_MS") { o.min_speech_duration_ms = v; }
    if let Some(v) = env("VAD_PAD_MS") { o.speech_pad_ms = v; }
    if let Some(v) = env("VAD_MIN_SILENCE_MS") { o.min_silence_duration_ms = v; }
    o
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 4 {
        eprintln!("usage: transcribe <ffmpeg> <speech_model_dir> <speaker_model.onnx> <audio> [speakers]");
        std::process::exit(2);
    }
    let speakers: Option<usize> = args.get(4).and_then(|s| s.parse().ok());
    let t0 = Instant::now();
    let wav = audio::decode_to_16k_mono(&PathBuf::from(&args[0]), &PathBuf::from(&args[3]))?;
    eprintln!("decoded {:.1}s of audio in {:.1}s", wav.len() as f64 / 16000.0, t0.elapsed().as_secs_f64());

    let t1 = Instant::now();
    let speech_dir = PathBuf::from(&args[1]);
    // The model family is recognised from the files in the directory.
    let model = if speech_dir.join(gigaam::ENCODER_FILE).exists() {
        SpeechModel::Russian(Quality::Standard)
    } else {
        SpeechModel::European
    };
    let mut engine = Engine::load(model, &speech_dir, &PathBuf::from(&args[2]))?;
    eprintln!("models loaded in {:.1}s", t1.elapsed().as_secs_f64());

    if let Ok(path) = std::env::var("HOTWORDS") {
        let words: Vec<String> = std::fs::read_to_string(path)?
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        eprintln!("vocabulary: {} words", words.len());
        let b = |n: &str, d: f32| std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        engine.set_vocabulary_with(&words, b("HOT_B0", asr_core::HOTWORD_START_BOOST), b("HOT_B1", asr_core::HOTWORD_CONTINUE_BOOST));
    }

    let t2 = Instant::now();
    let cancel = AtomicBool::new(false);
    let turns = engine.transcribe(&wav, &vad_options(), speakers, |_| {}, &cancel)?;
    let took = t2.elapsed().as_secs_f64();

    let n_speakers = turns.iter().map(|t| t.speaker).max().map_or(0, |m| m + 1);
    println!("# rust {model:?} + speakers  decode_time={took:.1}s  turns={}  speakers={n_speakers}", turns.len());
    for t in &turns {
        println!("[{} - {}] S{} {{{:.2}}}: {}", ts(t.start), ts(t.end), t.speaker + 1, t.confidence, t.text);
        if std::env::var("PRINT_WORDS").is_ok() {
            let words: Vec<String> =
                t.words.iter().map(|w| format!("{}@{:.2}-{:.2}~{:.2}", w.text, w.start, w.end, w.prob)).collect();
            println!("    {}", words.join(" "));
        }
    }
    eprintln!("transcribed in {:.1}s ({:.1}x real time)", took, wav.len() as f64 / 16000.0 / took);
    Ok(())
}
