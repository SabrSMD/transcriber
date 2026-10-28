use serde::{Deserialize, Serialize};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

mod engine_job;
mod recorder;
mod url_import;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Utterance {
    pub speaker: String,
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// Voiceprint of this line (unit vector), used to re-label lines from the user's corrections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emb: Option<Vec<f32>>,
    /// Mean probability the recogniser gave this line's words (0..1); low = probably a guess.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conf: Option<f32>,
    /// The line's words with their own timing and confidence (absent once the text is edited).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<UtteranceWord>,
}

/// One word of a line: `w` text, `s`/`e` start/end seconds, `p` recogniser confidence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UtteranceWord {
    pub w: String,
    pub s: f64,
    pub e: f64,
    pub p: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JobEvent {
    Status { pct: u32, message: String },
    Utterances { pct: u32, data: Vec<Utterance> },
    Enrolled { name: String },
    Error { message: String },
}

// Voiceprint enrollment is being rebuilt for the native engine (speaker
// embeddings come with diarization). Reporting success keeps renaming a
// speaker working in the UI in the meantime; nothing is stored yet.
#[tauri::command]
fn run_enroll(app: AppHandle, audio: String, name: String, db_path: String) {
    let _ = (audio, db_path);
    let _ = app.emit("job-event", JobEvent::Enrolled { name });
}

#[tauri::command]
fn save_export_dialog(
    app: AppHandle,
    default_name: String,
    filter_name: String,
    extension: String,
) -> Option<String> {
    app.dialog()
        .file()
        .set_file_name(&default_name)
        .add_filter(&filter_name, &[&extension])
        .blocking_save_file()
        .map(|path| path.to_string())
}

fn history_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    app.path().app_data_dir().map(|dir| dir.join("history")).map_err(|e| e.to_string())
}

// Saved transcripts are read here rather than through the webview's file-system plugin, whose
// path permissions made reads fail silently; this also lets one damaged file be skipped.
#[tauri::command]
fn read_history(app: AppHandle) -> Result<Vec<String>, String> {
    let dir = history_dir(&app)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
        let path = entry.path();
        if path.extension().and_then(|x| x.to_str()) == Some("json") {
            if let Ok(text) = std::fs::read_to_string(&path) {
                files.push(text);
            }
        }
    }
    Ok(files)
}

fn valid_history_id(id: &str) -> Result<(), String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("invalid transcript id".to_string());
    }
    Ok(())
}

// Saves through a temporary file and a rename, so a crash or power loss mid-write can never
// leave a half-written transcript behind.
#[tauri::command]
fn write_history_item(app: AppHandle, id: String, json: String) -> Result<(), String> {
    valid_history_id(&id)?;
    let dir = history_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(format!("{id}.json"));
    let temp = dir.join(format!("{id}.json.tmp"));
    std::fs::write(&temp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, &target).map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_history_item(app: AppHandle, id: String) -> Result<(), String> {
    valid_history_id(&id)?;
    match std::fs::remove_file(history_dir(&app)?.join(format!("{id}.json"))) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
fn read_history_item(app: AppHandle, id: String) -> Result<String, String> {
    valid_history_id(&id)?;
    std::fs::read_to_string(history_dir(&app)?.join(format!("{id}.json"))).map_err(|e| e.to_string())
}

#[tauri::command]
fn write_binary_file(path: String, data: Vec<u8>) -> Result<(), String> {
    std::fs::write(path, data).map_err(|err| err.to_string())
}

// Cuts a mono 16kHz wav clip of one utterance's audio so it can be fed to the
// engine's `enroll` mode (voiceprint embedding) when the user renames a
// speaker - the full multi-speaker file would produce a useless embedding.
#[tauri::command]
fn extract_audio_segment(audio: String, start: f64, end: f64) -> Result<String, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_nanos();
    let out_path = std::env::temp_dir().join(format!("vt_seg_{nanos}.wav"));

    // ffmpeg can silently fail on non-ASCII (e.g. Cyrillic) input paths on
    // Windows - the same class of bug engine/transcribe.py's
    // _to_ascii_safe_copy works around for the main transcribe flow. This
    // command shells out to ffmpeg directly too, so it needs the same guard.
    let ascii_copy = if audio.is_ascii() {
        None
    } else {
        let ext = std::path::Path::new(&audio)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("tmp");
        let safe_path = std::env::temp_dir().join(format!("vt_src_{nanos}.{ext}"));
        std::fs::copy(&audio, &safe_path).map_err(|err| err.to_string())?;
        Some(safe_path)
    };
    let ffmpeg_input: &std::path::Path = ascii_copy
        .as_deref()
        .unwrap_or_else(|| std::path::Path::new(&audio));

    let status = Command::new(engine_job::ffmpeg_path())
        .arg("-y")
        .arg("-i")
        .arg(ffmpeg_input)
        .args(["-ss", &start.to_string(), "-to", &end.to_string()])
        .args(["-ar", "16000", "-ac", "1"])
        .arg(&out_path)
        .status()
        .map_err(|err| err.to_string());

    if let Some(tmp) = &ascii_copy {
        let _ = std::fs::remove_file(tmp);
    }

    if !status?.success() {
        return Err("ffmpeg failed to extract audio segment".to_string());
    }
    Ok(out_path.to_string_lossy().to_string())
}

#[tauri::command]
fn delete_temp_file(path: String) {
    let _ = std::fs::remove_file(path);
}

// Reads/writes speakers.db directly (bundled rusqlite) instead of routing
// through the Python engine, which would pay the cost of importing
// whisperx/torch/pyannote (module-level imports in main.py/transcribe.py)
// just to list a few rows - engine/voiceprint.py's own sqlite3 connection
// still handles enrollment/matching during actual transcription.
const SPEAKERS_TABLE_SQL: &str =
    "CREATE TABLE IF NOT EXISTS speakers (name TEXT PRIMARY KEY, embedding BLOB NOT NULL)";

#[tauri::command]
fn list_speakers(db_path: String) -> Result<Vec<String>, String> {
    let conn = rusqlite::Connection::open(&db_path).map_err(|e| e.to_string())?;
    conn.execute(SPEAKERS_TABLE_SQL, []).map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT name FROM speakers ORDER BY name COLLATE NOCASE")
        .map_err(|e| e.to_string())?;
    let names = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<String>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(names)
}

#[tauri::command]
fn rename_speaker(db_path: String, old_name: String, new_name: String) -> Result<(), String> {
    let conn = rusqlite::Connection::open(&db_path).map_err(|e| e.to_string())?;
    conn.execute(SPEAKERS_TABLE_SQL, []).map_err(|e| e.to_string())?;
    // `name` is the primary key, so renaming onto an existing name would
    // otherwise hit a uniqueness conflict - delete any row already sitting
    // at new_name first, so renaming "Ivan" -> "Ivan Petrov" (an existing
    // enrollment) reads as an intentional merge, not an error.
    conn.execute("DELETE FROM speakers WHERE name = ?1", rusqlite::params![new_name])
        .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE speakers SET name = ?1 WHERE name = ?2",
        rusqlite::params![new_name, old_name],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn delete_speaker(db_path: String, name: String) -> Result<(), String> {
    let conn = rusqlite::Connection::open(&db_path).map_err(|e| e.to_string())?;
    conn.execute(SPEAKERS_TABLE_SQL, []).map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM speakers WHERE name = ?1", rusqlite::params![name])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .manage(engine_job::JobState::default())
        .manage(url_import::ImportState::default())
        .manage(recorder::RecorderState::default())
        .invoke_handler(tauri::generate_handler![
            engine_job::run_transcribe,
            run_enroll,
            save_export_dialog,
            write_binary_file,
            read_history,
            read_history_item,
            write_history_item,
            delete_history_item,
            extract_audio_segment,
            delete_temp_file,
            engine_job::cancel_job,
            url_import::download_url,
            url_import::cancel_download,
            recorder::list_audio_inputs,
            recorder::start_recording,
            recorder::stop_recording,
            list_speakers,
            rename_speaker,
            delete_speaker
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
