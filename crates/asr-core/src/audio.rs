use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::{Command, Stdio};

pub const SAMPLE_RATE: usize = 16_000;

/// Decodes any audio/video file ffmpeg understands into 16 kHz mono f32 samples.
pub fn decode_to_16k_mono(ffmpeg: &Path, input: &Path) -> Result<Vec<f32>> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-nostdin", "-v", "error", "-i"])
        .arg(input)
        .args(["-vn", "-f", "f32le", "-ac", "1", "-ar", "16000", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let output = cmd
        .output()
        .with_context(|| format!("failed to start ffmpeg at {}", ffmpeg.display()))?;
    if !output.status.success() {
        bail!(
            "ffmpeg could not decode {}: {}",
            input.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    if output.stdout.len() < 4 {
        bail!("{} contains no audio", input.display());
    }
    Ok(output
        .stdout
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect())
}
