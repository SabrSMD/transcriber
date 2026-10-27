//! Small helpers around `ort`: one process-wide environment (telemetry off) and error conversion.

use anyhow::Result;
use ort::environment::Environment;
use std::sync::OnceLock;

static ENV: OnceLock<Environment> = OnceLock::new();

/// The single ONNX Runtime environment for this process. Telemetry is always disabled:
/// the app promises fully offline operation.
pub fn env() -> Result<Environment> {
    if let Some(env) = ENV.get() {
        return Ok(env.clone());
    }
    let env = ort::init()
        .with_name("transcriber")
        .with_telemetry(false)
        .build()
        .ort()?;
    let _ = ENV.set(env.clone());
    Ok(ENV.get().cloned().unwrap_or(env))
}

/// `ort::Error` is not `Send + Sync`, so it can't go straight into `anyhow`.
pub trait OrtResultExt<T> {
    fn ort(self) -> Result<T>;
}

impl<T, R> OrtResultExt<T> for std::result::Result<T, ort::Error<R>> {
    fn ort(self) -> Result<T> {
        self.map_err(|e| anyhow::anyhow!("onnxruntime: {e}"))
    }
}
