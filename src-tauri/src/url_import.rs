//! "Download from a link": fetches the audio of a web page/video with yt-dlp, which is itself
//! downloaded on first use (pinned to the project's own published checksums) so it never
//! has to ship in the installer and can be refreshed when sites change.

use anyhow::{bail, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter, Manager};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const RELEASE_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
// yt-dlp changes whenever sites do; refresh the downloader if it is older than this.
const MAX_AGE: Duration = Duration::from_secs(14 * 24 * 3600);

#[cfg(windows)]
const ASSET: &str = "yt-dlp.exe";
#[cfg(target_os = "macos")]
const ASSET: &str = "yt-dlp_macos";
#[cfg(all(unix, not(target_os = "macos")))]
const ASSET: &str = "yt-dlp_linux";

#[derive(Default)]
pub struct ImportState {
    cancel: Arc<AtomicBool>,
    child: Arc<Mutex<Option<std::process::Child>>>,
    busy: Arc<AtomicBool>,
}

#[derive(Clone, Serialize)]
struct ImportEvent {
    pct: u32,
    message: String,
}

fn progress(app: &AppHandle, pct: u32, message: impl Into<String>) {
    let _ = app.emit("import-event", ImportEvent { pct, message: message.into() });
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .build()
        .into()
}

fn fetch_downloader(dest: &Path) -> Result<()> {
    let agent = agent();
    let sums = agent
        .get(format!("{RELEASE_BASE}/SHA2-256SUMS"))
        .call()
        .context("could not reach the downloader's release page")?
        .body_mut()
        .read_to_string()?;
    let expected = sums
        .lines()
        .find_map(|line| {
            let (hash, name) = line.split_once(char::is_whitespace)?;
            (name.trim().trim_start_matches('*') == ASSET).then(|| hash.to_lowercase())
        })
        .context("the release has no checksum for this platform")?;

    let mut response = agent.get(format!("{RELEASE_BASE}/{ASSET}")).call()?;
    let mut data = Vec::new();
    response.body_mut().as_reader().read_to_end(&mut data)?;
    let actual: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if actual != expected {
        bail!("the downloaded tool failed its integrity check and was discarded");
    }

    let part = dest.with_extension("part");
    std::fs::File::create(&part)?.write_all(&data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
    }
    if let Err(err) = std::fs::rename(&part, dest) {
        // Windows cannot replace an existing file with rename. The downloaded file has already
        // passed its checksum, so replacing an older copy is safe here.
        if dest.exists() {
            std::fs::remove_file(dest)?;
            std::fs::rename(&part, dest)?;
        } else {
            return Err(err.into());
        }
    }
    Ok(())
}

fn ensure_downloader(app: &AppHandle) -> Result<PathBuf> {
    let dir = app.path().app_data_dir().context("no app data directory")?.join("tools");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(ASSET);
    let age = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok());
    match age {
        Some(age) if age < MAX_AGE => {}
        Some(_) => {
            // A failed refresh is harmless: the existing copy usually still works.
            progress(app, 0, "Updating the download tool...");
            let _ = fetch_downloader(&path);
        }
        None => {
            progress(app, 0, "Downloading the download tool (one time, ~20 MB)...");
            fetch_downloader(&path)?;
        }
    }
    Ok(path)
}

fn parse_percent(line: &str) -> Option<f32> {
    line.strip_prefix("download:")?.trim().trim_end_matches('%').trim().parse().ok()
}

// Browsers yt-dlp can read a login from. Anything else is rejected rather than passed through.
const COOKIE_BROWSERS: &[&str] = &["firefox", "edge", "chrome", "brave", "chromium", "opera", "vivaldi"];

fn run_import(app: &AppHandle, url: &str, browser: Option<&str>, cancel: &AtomicBool, slot: &Mutex<Option<std::process::Child>>) -> Result<String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        bail!("Enter a web address starting with http:// or https://");
    }
    {
        let guard = slot.lock().map_err(|_| anyhow::anyhow!("state poisoned"))?;
        if guard.is_some() {
            bail!("A link download is already in progress.");
        }
    }
    let tool = ensure_downloader(app)?;
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    // One folder per download, so the finished file can be found without trusting printed text.
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_millis();
    let out_dir = app.path().app_data_dir().context("no app data directory")?.join("downloads").join(stamp.to_string());
    std::fs::create_dir_all(&out_dir)?;
    let ffmpeg = crate::engine_job::ffmpeg_path();

    if let Some(name) = browser {
        if !COOKIE_BROWSERS.contains(&name) {
            bail!("Unsupported browser for sign-in: {name}");
        }
    }

    progress(app, 0, "Connecting...");
    let mut command = Command::new(&tool);
    if let Some(name) = browser {
        command.args(["--cookies-from-browser", name]);
    }
    command
        .args(["--no-playlist", "--no-warnings", "--newline", "--windows-filenames", "--encoding", "utf-8"])
        .args(["-f", "bestaudio/best"])
        .args(["--progress-template", "download:%(progress._percent_str)s"])
        .arg("--ffmpeg-location")
        .arg(&ffmpeg)
        .arg("-o")
        .arg(out_dir.join("%(title).100B [%(id)s].%(ext)s"))
        .arg("--")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = command.spawn().context("could not start the download tool")?;
    if cancel.load(Ordering::Relaxed) {
        let _ = child.kill();
        bail!("cancelled");
    }
    let stdout = child.stdout.take().context("no output from the download tool")?;
    let mut stderr = child.stderr.take().context("no error output from the download tool")?;
    *slot.lock().map_err(|_| anyhow::anyhow!("state poisoned"))? = Some(child);

    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });

    // Read raw bytes: a stray non-UTF-8 byte must not end the loop early.
    let mut reader = BufReader::new(stdout);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        if reader.read_until(b'\n', &mut raw)? == 0 {
            break;
        }
        if let Some(pct) = parse_percent(&String::from_utf8_lossy(&raw)) {
            progress(app, pct as u32, format!("Downloading... {pct:.0}%"));
        }
    }
    let status = {
        let mut guard = slot.lock().map_err(|_| anyhow::anyhow!("state poisoned"))?;
        guard.take().map(|mut c| c.wait()).transpose()?
    };
    let error_text = errors.join().unwrap_or_default();

    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    // The finished file is the largest one in this download's folder (leftover `.part` /
    // `.ytdl` fragments are ignored).
    let finished = std::fs::read_dir(&out_dir)?
        .filter_map(|e| e.ok())
        .filter(|e| !matches!(e.path().extension().and_then(|x| x.to_str()), Some("part" | "ytdl")))
        .filter_map(|e| Some((e.metadata().ok()?.len(), e.path())))
        .max_by_key(|(len, _)| *len)
        .map(|(_, path)| path.to_string_lossy().into_owned());
    match (status, finished) {
        (Some(s), Some(path)) if s.success() => Ok(path),
        _ => {
            let reason = error_text
                .lines()
                .rev()
                .find(|l| l.contains("ERROR"))
                .map(|l| l.trim().trim_start_matches("ERROR:").trim().to_string())
                .unwrap_or_else(|| "the download did not produce a file".to_string());
            bail!("Could not download this link: {reason}")
        }
    }
}

/// Downloads the audio behind `url` and returns the local file path.
#[tauri::command]
pub async fn download_url(app: AppHandle, state: tauri::State<'_, ImportState>, url: String, browser: Option<String>) -> Result<String, String> {
    let cancel = state.cancel.clone();
    let slot = state.child.clone();
    let busy = state.busy.clone();
    if busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return Err("A link download is already in progress.".to_string());
    }
    cancel.store(false, Ordering::SeqCst);
    let result = tauri::async_runtime::spawn_blocking(move || {
        run_import(&app, url.trim(), browser.as_deref().filter(|b| !b.is_empty()), &cancel, &slot).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string());
    busy.store(false, Ordering::SeqCst);
    result?
}

#[tauri::command]
pub fn cancel_download(state: tauri::State<'_, ImportState>) {
    state.cancel.store(true, Ordering::SeqCst);
    if let Ok(mut guard) = state.child.lock() {
        if let Some(child) = guard.as_mut() {
            let _ = child.kill();
        }
    }
}
