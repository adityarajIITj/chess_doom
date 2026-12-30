use anyhow::{Context, Result};
use chessdoom_codec::uci::decode_uci_to_writer;
use clap::Parser;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "decoder", about = "Stage 1: Decode 16-ply UCI chess games back into the original binary")]
struct Args {
    /// Input UCI file path
    input: PathBuf,
    /// Output restored binary file path
    #[arg(short, long)]
    output: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let in_file = File::open(&args.input)
        .with_context(|| format!("failed to open input file {}", args.input.display()))?;
    let reader = BufReader::with_capacity(256 * 1024, in_file);

    let mut out_bytes = Vec::new();
    let comp_len = decode_uci_to_writer(reader, &mut out_bytes)?;

    let mut hasher = Sha256::new();
    hasher.update(&out_bytes);
    let sha = hasher.finalize();

    let out_file = File::create(&args.output)
        .with_context(|| format!("failed to create output file {}", args.output.display()))?;
    let mut writer = BufWriter::new(out_file);
    writer.write_all(&out_bytes)?;
    writer.flush()?;

    println!(
        "Decoded {} compressed bytes -> {} bytes -> {}",
        comp_len,
        out_bytes.len(),
        args.output.display()
    );
    let sha_hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
    println!("Output SHA-256: {sha_hex}");
    Ok(())
}
