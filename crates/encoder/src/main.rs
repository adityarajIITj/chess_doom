use anyhow::{Context, Result};
use chessdoom_codec::{uci::encode_raw_to_uci, DEFAULT_ZSTD_LEVEL};
use clap::Parser;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "encoder", about = "Stage 1: Encode arbitrary binary files into 16-ply UCI chess games")]
struct Args {
    /// Input binary file path
    input: PathBuf,
    /// Output UCI file path
    #[arg(short, long)]
    output: PathBuf,
    /// Zstd compression level (1..=22)
    #[arg(short, long, default_value_t = DEFAULT_ZSTD_LEVEL)]
    level: i32,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let raw = std::fs::read(&args.input)
        .with_context(|| format!("failed to read input file {}", args.input.display()))?;

    let mut hasher = Sha256::new();
    hasher.update(&raw);
    let sha = hasher.finalize();

    let file = File::create(&args.output)
        .with_context(|| format!("failed to create output file {}", args.output.display()))?;
    let mut writer = BufWriter::with_capacity(256 * 1024, file);

    let (comp_len, games) = encode_raw_to_uci(&raw, args.level, &mut writer)?;
    writer.flush()?;

    println!(
        "Encoded {} bytes -> {} bytes compressed -> {} games (16 plies each) -> {}",
        raw.len(),
        comp_len,
        games,
        args.output.display()
    );
    let sha_hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
    println!("Input SHA-256: {sha_hex}");
    Ok(())
}

use std::io::Write;
