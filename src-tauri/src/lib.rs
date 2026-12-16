use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

mod engine_job;
mod recorder;
mod speaker_library;
mod url_import;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Utterance {
    pub speaker: String,
    pub text: String,
    pub start: f64,
    pub end: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emb: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conf: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<UtteranceWord>,
}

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
    Error { message: String },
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
    // Include a high-resolution timestamp so concurrent writes from this process cannot share a
    // temporary file before either one is renamed into place.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let temp = dir.join(format!("{id}.json.{}.{}.tmp", std::process::id(), stamp));
    std::fs::write(&temp, json).map_err(|e| e.to_string())?;
    if let Err(err) = std::fs::rename(&temp, &target) {
        // std::fs::rename replaces an existing file on Unix but fails with AlreadyExists on
        // Windows. Preserve the same overwrite behavior on every supported platform.
        if target.exists() {
            std::fs::remove_file(&target).map_err(|e| e.to_string())?;
            std::fs::rename(&temp, &target).map_err(|e| e.to_string())
        } else {
            Err(err.to_string())
        }
    } else {
        Ok(())
    }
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
            save_export_dialog,
            write_binary_file,
            speaker_library::list_speakers,
            speaker_library::enroll_speaker,
            speaker_library::rename_speaker,
            speaker_library::delete_speaker,
            read_history,
            read_history_item,
            write_history_item,
            delete_history_item,
            engine_job::cancel_job,
            url_import::download_url,
            url_import::cancel_download,
            recorder::list_audio_inputs,
            recorder::start_recording,
            recorder::stop_recording,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
