//! Records from a microphone or, where the OS allows it, from the system's audio output
//! ("what you hear"), straight to a WAV file the normal transcription flow can pick up.
//!
//! Windows (WASAPI) and macOS 14.6+ can capture an output device's loopback; on Linux the
//! output's "monitor" source is listed as an ordinary input.

use anyhow::{anyhow, bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{DeviceId, FromSample, I24, Sample, SampleFormat, U24};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Serialize)]
pub struct InputDevice {
    /// `in|<id>` for a microphone/line input, `out|<id>` for loopback of an output.
    pub id: String,
    pub name: String,
    pub system: bool,
}

#[derive(Clone, Serialize)]
struct LevelEvent {
    elapsed: f64,
    level: f32,
}

struct Session {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<Result<String>>,
}

#[derive(Default)]
pub struct RecorderState {
    session: Mutex<Option<Session>>,
}

#[tauri::command]
pub fn list_audio_inputs() -> Vec<InputDevice> {
    let host = cpal::default_host();
    let mut microphones = Vec::new();
    let mut outputs = Vec::new();
    if let Ok(devices) = host.devices() {
        for device in devices {
            let (Ok(id), Ok(description)) = (device.id(), device.description()) else {
                continue;
            };
            let name = description.name().to_string();
            if device.supports_input() {
                microphones.push(InputDevice { id: format!("in|{id}"), name: name.clone(), system: false });
            }
            // Capturing an output device records everything played through it.
            #[cfg(any(windows, target_os = "macos"))]
            if device.supports_output() {
                outputs.push(InputDevice {
                    id: format!("out|{id}"),
                    name: format!("System audio - {name}"),
                    system: true,
                });
            }
        }
    }
    outputs.extend(microphones);
    outputs
}

fn find_device(host: &cpal::Host, spec: &str) -> Result<(cpal::Device, bool)> {
    let (kind, id) = spec.split_once('|').context("unknown audio source")?;
    let id: DeviceId = id.parse().map_err(|_| anyhow!("unknown audio source"))?;
    let device = host.device_by_id(&id).context("that audio device is no longer available")?;
    Ok((device, kind == "out"))
}

/// Opens the stream; the audio callback sends mono f32 chunks to the writer through `tx`.
fn build_stream(device: &cpal::Device, loopback: bool, tx: mpsc::Sender<Vec<f32>>) -> Result<(cpal::Stream, u32)> {
    let config = if loopback { device.default_output_config() } else { device.default_input_config() }
        .map_err(|e| anyhow!("{e}"))?;
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    let format = config.sample_format();

    fn forward<T: Sample>(tx: &mpsc::Sender<Vec<f32>>, channels: usize, data: &[T])
    where
        f32: FromSample<T>,
    {
        let mono: Vec<f32> = data
            .chunks(channels.max(1))
            .map(|frame| frame.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / frame.len() as f32)
            .collect();
        let _ = tx.send(mono);
    }
    let on_error = |err: cpal::Error| eprintln!("recording stream error: {err}");

    let stream = match format {
        SampleFormat::F32 => {
            device.build_input_stream(config.into(), move |d: &[f32], _: &_| forward(&tx, channels, d), on_error, None)
        }
        SampleFormat::I16 => {
            device.build_input_stream(config.into(), move |d: &[i16], _: &_| forward(&tx, channels, d), on_error, None)
        }
        SampleFormat::I32 => {
            device.build_input_stream(config.into(), move |d: &[i32], _: &_| forward(&tx, channels, d), on_error, None)
        }
        SampleFormat::I8 => {
            device.build_input_stream(config.into(), move |d: &[i8], _: &_| forward(&tx, channels, d), on_error, None)
        }
        SampleFormat::I24 => {
            device.build_input_stream(config.into(), move |d: &[I24], _: &_| forward(&tx, channels, d), on_error, None)
        }
        SampleFormat::I64 => {
            device.build_input_stream(config.into(), move |d: &[i64], _: &_| forward(&tx, channels, d), on_error, None)
        }
        SampleFormat::U8 => {
            device.build_input_stream(config.into(), move |d: &[u8], _: &_| forward(&tx, channels, d), on_error, None)
        }
        SampleFormat::U16 => {
            device.build_input_stream(config.into(), move |d: &[u16], _: &_| forward(&tx, channels, d), on_error, None)
        }
        SampleFormat::U24 => {
            device.build_input_stream(config.into(), move |d: &[U24], _: &_| forward(&tx, channels, d), on_error, None)
        }
        SampleFormat::U32 => {
            device.build_input_stream(config.into(), move |d: &[u32], _: &_| forward(&tx, channels, d), on_error, None)
        }
        other => bail!("this audio device uses an unsupported sample format ({other})"),
    }
    .map_err(|e| anyhow!("{e}"))?;
    Ok((stream, rate as u32))
}

fn record(app: &AppHandle, spec: &str, stop: &AtomicBool, ready: &mpsc::Sender<Result<(), String>>) -> Result<String> {
    let setup = || -> Result<_> {
        let host = cpal::default_host();
        let (device, loopback) = find_device(&host, spec)?;
        let (tx, rx) = mpsc::channel::<Vec<f32>>();
        let (stream, rate) = build_stream(&device, loopback, tx)?;

        let dir = app.path().app_data_dir().context("no app data directory")?.join("recordings");
        std::fs::create_dir_all(&dir)?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let path = dir.join(format!("Recording {stamp}.wav"));
        let writer = hound::WavWriter::create(
            &path,
            hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int },
        )?;
        stream.play().map_err(|e| anyhow!("{e}"))?;
        Ok((stream, rx, writer, path, rate))
    };
    let (stream, rx, mut writer, path, rate) = match setup() {
        Ok(parts) => parts,
        Err(err) => {
            let _ = ready.send(Err(format!("{err:#}")));
            return Err(err);
        }
    };
    let _ = ready.send(Ok(()));
    if stop.load(Ordering::Relaxed) {
        drop(stream);
        writer.finalize()?;
        let _ = std::fs::remove_file(&path);
        bail!("recording stopped before the audio device was ready");
    }

    let mut last_emit = Instant::now();
    let mut peak = 0f32;
    let mut written: u64 = 0;
    while !stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(chunk) => {
                for sample in chunk {
                    peak = peak.max(sample.abs());
                    writer.write_sample((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
                    written += 1;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if last_emit.elapsed() >= Duration::from_millis(100) {
            let _ = app.emit("record-level", LevelEvent { elapsed: written as f64 / rate as f64, level: peak.min(1.0) });
            peak = 0.0;
            last_emit = Instant::now();
        }
    }
    drop(stream);
    writer.finalize()?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn start_recording(app: AppHandle, state: tauri::State<'_, RecorderState>, device: String) -> Result<(), String> {
    let mut slot = state.session.lock().map_err(|_| "recorder state poisoned".to_string())?;
    if slot.is_some() {
        return Err("A recording is already in progress.".into());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::channel();
    let thread_stop = stop.clone();
    let handle = std::thread::spawn(move || record(&app, &device, &thread_stop, &ready_tx));
    match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => {
            *slot = Some(Session { stop, handle });
            Ok(())
        }
        Ok(Err(message)) => {
            let _ = handle.join();
            Err(message)
        }
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            // Do not join here: a platform audio API can block while opening a device, which
            // would turn this startup timeout into an indefinite hang. The stop flag prevents a
            // worker that becomes ready late from entering its recording loop; it will finalize
            // its empty file and exit on its own.
            drop(handle);
            Err("The audio device did not respond within 10 seconds.".into())
        }
    }
}

/// Stops the recording and returns the path of the finished WAV file.
#[tauri::command]
pub fn stop_recording(state: tauri::State<'_, RecorderState>) -> Result<String, String> {
    let session = state
        .session
        .lock()
        .map_err(|_| "recorder state poisoned".to_string())?
        .take()
        .ok_or_else(|| "No recording is in progress.".to_string())?;
    session.stop.store(true, Ordering::SeqCst);
    session
        .handle
        .join()
        .map_err(|_| "The recorder crashed.".to_string())?
        .map_err(|e| format!("{e:#}"))
}
