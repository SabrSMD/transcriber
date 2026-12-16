//! Model files: pinned remote locations, integrity checking and a resumable downloader.

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use ureq::config::IpFamily;

// Every URL is pinned to an exact upstream revision, and every file to a SHA-256.
macro_rules! gigaam_url {
    ($f:literal) => {
        concat!(
            "https://huggingface.co/istupakov/gigaam-v3-onnx/resolve/322c3b29492673eb7d0b434bfa9dfb8653e34d02/",
            $f
        )
    };
}

macro_rules! parakeet_url {
    ($f:literal) => {
        concat!(
            "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/8f23f0c03c8761650bdb5b40aaf3e40d2c15f1ce/",
            $f
        )
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Standard,
    Maximum,
}

#[derive(Debug, Clone, Copy)]
pub struct ModelFile {
    pub url: &'static str,
    /// File name the engine expects locally.
    pub local: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

const STANDARD: &[ModelFile] = &[
    ModelFile {
        url: gigaam_url!("v3_e2e_rnnt_encoder.int8.onnx"),
        local: "v3_e2e_rnnt_encoder.onnx",
        size: 224_570_477,
        sha256: "4e0e076a6076cd110277e529b8ac8f32cd5297f7fbebad5341ae8ddb7d00817b",
    },
    ModelFile {
        url: gigaam_url!("v3_e2e_rnnt_decoder.int8.onnx"),
        local: "v3_e2e_rnnt_decoder.onnx",
        size: 1_159_170,
        sha256: "89014e134865615b91e037157e46e389b1271e6072460efc010ea08e61e23146",
    },
    ModelFile {
        url: gigaam_url!("v3_e2e_rnnt_joint.int8.onnx"),
        local: "v3_e2e_rnnt_joint.onnx",
        size: 687_791,
        sha256: "ade116563dbf66e503b0994efab6b5861412743e52bf31c39fc3fffa3783d5d1",
    },
    ModelFile {
        url: gigaam_url!("v3_e2e_rnnt_vocab.txt"),
        local: "v3_e2e_rnnt_vocab.txt",
        size: 13_354,
        sha256: "39abae20e692998290c574e606f11a9edef2902a1995463fcff63d1490cf22b7",
    },
];

const MAXIMUM: &[ModelFile] = &[
    ModelFile {
        url: gigaam_url!("v3_e2e_rnnt_encoder.onnx"),
        local: "v3_e2e_rnnt_encoder.onnx",
        size: 885_084_534,
        sha256: "cd60b3764a832e8560ae6d3ad0b10adc1a42ffae412b9476f25620aae4f4a508",
    },
    ModelFile {
        url: gigaam_url!("v3_e2e_rnnt_decoder.onnx"),
        local: "v3_e2e_rnnt_decoder.onnx",
        size: 4_599_910,
        sha256: "7b0a16d67fd2cb37061decc93c69e364a9ab27afee3c57495d55b1c974cf7231",
    },
    ModelFile {
        url: gigaam_url!("v3_e2e_rnnt_joint.onnx"),
        local: "v3_e2e_rnnt_joint.onnx",
        size: 2_712_896,
        sha256: "602ff7017a93311aad34df1437c8d7f49911353c13d6eae7a6ee7b041339465c",
    },
    ModelFile {
        url: gigaam_url!("v3_e2e_rnnt_vocab.txt"),
        local: "v3_e2e_rnnt_vocab.txt",
        size: 13_354,
        sha256: "39abae20e692998290c574e606f11a9edef2902a1995463fcff63d1490cf22b7",
    },
];

const EUROPEAN: &[ModelFile] = &[
    ModelFile {
        url: parakeet_url!("encoder-model.int8.onnx"),
        local: "encoder-model.onnx",
        size: 652_183_999,
        sha256: "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09",
    },
    ModelFile {
        url: parakeet_url!("decoder_joint-model.int8.onnx"),
        local: "decoder_joint-model.onnx",
        size: 18_202_004,
        sha256: "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70",
    },
    ModelFile {
        url: parakeet_url!("vocab.txt"),
        local: "vocab.txt",
        size: 93_939,
        sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
    },
];

const SPEAKER: &[ModelFile] = &[ModelFile {
    url: "https://huggingface.co/onnx-community/wespeaker-voxceleb-resnet34-LM/resolve/6a61a1833ff2583aabeba044f5c8221f00b67ceb/onnx/model.onnx",
    local: "model.onnx",
    size: 26_535_549,
    sha256: "3955447b0499dc9e0a4541a895df08b03c69098eba4e56c02b5603e9f7f4fcbb",
}];
const SPEAKER_DIR: &str = "speaker-wespeaker-resnet34";
const VERIFIED_MARKER: &str = ".verified";

impl Quality {
    pub fn files(self) -> &'static [ModelFile] {
        match self {
            Quality::Standard => STANDARD,
            Quality::Maximum => MAXIMUM,
        }
    }

    pub fn dir_name(self) -> &'static str {
        match self {
            Quality::Standard => "gigaam-v3-rnnt-int8",
            Quality::Maximum => "gigaam-v3-rnnt-fp32",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeechModel {
    Russian(Quality),
    European,
}

impl SpeechModel {
    pub fn files(self) -> &'static [ModelFile] {
        match self {
            SpeechModel::Russian(quality) => quality.files(),
            SpeechModel::European => EUROPEAN,
        }
    }

    pub fn dir_name(self) -> &'static str {
        match self {
            SpeechModel::Russian(quality) => quality.dir_name(),
            SpeechModel::European => "parakeet-tdt-v3-int8",
        }
    }

    pub fn total_bytes(self) -> u64 {
        self.files().iter().chain(SPEAKER).map(|f| f.size).sum()
    }
}

pub fn model_dir(root: &Path, model: SpeechModel) -> PathBuf {
    root.join(model.dir_name())
}

pub fn speaker_model_path(root: &Path) -> PathBuf {
    root.join(SPEAKER_DIR).join(SPEAKER[0].local)
}

fn complete(dir: &Path, files: &[ModelFile]) -> bool {
    files
        .iter()
        .all(|f| fs::metadata(dir.join(f.local)).map(|m| m.len() == f.size).unwrap_or(false))
}

fn marker_contents(files: &[ModelFile]) -> String {
    files.iter().map(|f| format!("{} {}\n", f.local, f.sha256)).collect()
}

fn verified(dir: &Path, files: &[ModelFile]) -> bool {
    fs::read_to_string(dir.join(VERIFIED_MARKER))
        .map(|contents| contents == marker_contents(files))
        .unwrap_or(false)
}

fn mark_verified(dir: &Path, files: &[ModelFile]) -> Result<()> {
    let marker = dir.join(VERIFIED_MARKER);
    let part = dir.join(format!("{VERIFIED_MARKER}.part"));
    fs::write(&part, marker_contents(files))?;
    if let Err(err) = fs::rename(&part, &marker) {
        // Windows does not replace an existing file with rename, unlike Unix.
        if marker.exists() {
            fs::remove_file(&marker)?;
            fs::rename(&part, &marker)?;
        } else {
            return Err(err.into());
        }
    }
    Ok(())
}

/// Cheap check (existence + size); the full checksum happens once, at download time.
pub fn is_installed(root: &Path, model: SpeechModel) -> bool {
    complete(&model_dir(root, model), model.files())
        && verified(&model_dir(root, model), model.files())
        && complete(&root.join(SPEAKER_DIR), SPEAKER)
        && verified(&root.join(SPEAKER_DIR), SPEAKER)
}

#[derive(Debug, Clone)]
pub struct Progress {
    pub file: &'static str,
    pub downloaded: u64,
    pub total: u64,
}

fn sha256_of(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// One download attempt for `file` into `part`, resuming from whatever is already there.
fn download_part(
    file: &ModelFile,
    part: &Path,
    family: IpFamily,
    done_before: u64,
    total: u64,
    on_progress: &mut impl FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<()> {
    let mut have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    if have > file.size {
        fs::remove_file(part)?;
        have = 0;
    }
    if have == file.size {
        return Ok(());
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .ip_family(family)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .build()
        .into();
    let mut request = agent.get(file.url);
    if have > 0 {
        request = request.header("Range", format!("bytes={have}-"));
    }
    let mut response = request.call().with_context(|| format!("downloading {}", file.url))?;
    let resumed = response.status().as_u16() == 206;
    let mut out = OpenOptions::new().create(true).write(true).open(part)?;
    if resumed {
        out.seek(SeekFrom::End(0))?;
    } else {
        out.set_len(0)?;
        out.seek(SeekFrom::Start(0))?;
        have = 0;
    }

    let mut reader = response.body_mut().as_reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut written = have;
    let mut last_report = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            out.flush()?;
            bail!("cancelled");
        }
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(err) => {
                // Keep what arrived so the next attempt resumes from here.
                out.flush()?;
                return Err(err).with_context(|| format!("reading {}", file.url));
            }
        };
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        written += n as u64;
        if last_report.elapsed() >= Duration::from_millis(150) {
            on_progress(Progress { file: file.local, downloaded: done_before + written, total });
            last_report = Instant::now();
        }
    }
    out.flush()?;
    Ok(())
}

pub fn ensure(
    root: &Path,
    model: SpeechModel,
    mut on_progress: impl FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let speech_dir = model_dir(root, model);
    let speaker_dir = root.join(SPEAKER_DIR);
    let jobs: Vec<(&Path, &ModelFile)> = model
        .files()
        .iter()
        .map(|f| (speech_dir.as_path(), f))
        .chain(SPEAKER.iter().map(|f| (speaker_dir.as_path(), f)))
        .collect();

    let total = model.total_bytes();
    let mut done_before: u64 = 0;

    for (dir, file) in jobs {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let target = dir.join(file.local);
        let directory_files = if dir == speech_dir.as_path() { model.files() } else { SPEAKER };
        if complete(dir, directory_files) && verified(dir, directory_files) {
            done_before += file.size;
            on_progress(Progress { file: file.local, downloaded: done_before, total });
            continue;
        }
        if fs::metadata(&target).map(|m| m.len() == file.size).unwrap_or(false) {
            if sha256_of(&target)? == file.sha256 {
                done_before += file.size;
                on_progress(Progress { file: file.local, downloaded: done_before, total });
                continue;
            }
            let _ = fs::remove_file(&target);
        }

        let part = dir.join(format!("{}.part", file.local));
        // Flaky connections are common with files this large: retry, each time resuming from
        // what is already on disk. After the first failure, stick to IPv4 (a broken IPv6 route
        // is a classic cause of "timeout: connect" when other tools work fine).
        const ATTEMPTS: u32 = 5;
        for attempt in 0..ATTEMPTS {
            let family = if attempt == 0 { IpFamily::Any } else { IpFamily::Ipv4Only };
            match download_part(file, &part, family, done_before, total, &mut on_progress, cancel) {
                Ok(()) => break,
                Err(err) if cancel.load(Ordering::Relaxed) => return Err(err),
                Err(err) if attempt + 1 == ATTEMPTS => {
                    return Err(err.context(format!(
                        "could not download {} after {ATTEMPTS} attempts; check your internet connection                          (is huggingface.co reachable?) and try again - progress is kept",
                        file.local
                    )));
                }
                Err(_) => {
                    // Back off 2, 4, 8, 16 s, waking early if the user cancels.
                    let wait = Duration::from_secs(2u64 << attempt);
                    let until = Instant::now() + wait;
                    while Instant::now() < until {
                        if cancel.load(Ordering::Relaxed) {
                            bail!("cancelled");
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
            }
        }

        let size = fs::metadata(&part)?.len();
        if size != file.size {
            bail!("{} is incomplete ({size} of {} bytes); try again", file.local, file.size);
        }
        if sha256_of(&part)? != file.sha256 {
            let _ = fs::remove_file(&part);
            bail!("{} failed its integrity check and was discarded; try again", file.local);
        }
        if let Err(err) = fs::rename(&part, &target) {
            if target.exists() {
                fs::remove_file(&target)?;
                fs::rename(&part, &target)?;
            } else {
                return Err(err.into());
            }
        }
        done_before += file.size;
        on_progress(Progress { file: file.local, downloaded: done_before, total });
    }
    mark_verified(&speech_dir, model.files())?;
    mark_verified(&speaker_dir, SPEAKER)?;
    Ok(speech_dir)
}
