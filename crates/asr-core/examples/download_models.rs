//! Development tool: download_models <models-root> <standard|maximum|european>
use asr_core::models::{self, Quality, SpeechModel};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprintln!("usage: download_models <models-root> <standard|maximum|european>");
        std::process::exit(2);
    }
    let model = match args[1].as_str() {
        "maximum" => SpeechModel::Russian(Quality::Maximum),
        "european" => SpeechModel::European,
        _ => SpeechModel::Russian(Quality::Standard),
    };
    let cancel = AtomicBool::new(false);
    let mut last_pct = u64::MAX;
    let dir = models::ensure(&PathBuf::from(&args[0]), model, |p| {
        let pct = p.downloaded * 100 / p.total.max(1);
        if pct != last_pct {
            last_pct = pct;
            eprint!("\r{pct:3}%  {:.0} / {:.0} MB  ({})        ", p.downloaded as f64 / 1e6, p.total as f64 / 1e6, p.file);
        }
    }, &cancel)?;
    eprintln!("\nready: {}", dir.display());
    Ok(())
}
