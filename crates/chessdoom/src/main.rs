use anyhow::{Context, Result};
use chessdoom_codec::pgn::{
    decode_pgn_streaming, encode_to_pgn_chunked, encode_to_pgn_single_game, MODE_CHUNKED_16,
};
use chessdoom_codec::DEFAULT_ZSTD_LEVEL;
use clap::{Parser, Subcommand};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::time::Instant;

#[derive(Parser, Debug)]
#[command(
    name = "chessdoom",
    about = "Pack arbitrary binaries or DOOM1.WAD into spec-compliant PGN chess games and run PureDOOM directly from RAM."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Compress and encode a file (e.g. DOOM1.WAD) into a spec-compliant .pgn file
    Pack {
        /// Input binary or WAD file
        input: PathBuf,
        /// Output .pgn file
        #[arg(short, long)]
        output: PathBuf,
        /// Zstd compression level (1..=22)
        #[arg(short, long, default_value_t = DEFAULT_ZSTD_LEVEL)]
        level: i32,
        /// Encode the entire payload into one continuous chess game (Game #2)
        #[arg(long)]
        single_game: bool,
    },
    /// Stream-decode a .pgn file in O(1) RAM back to its original binary file
    Unpack {
        /// Input .pgn file
        input: PathBuf,
        /// Output restored file
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Stream-decode a .pgn file straight into RAM and verify its magic/CRC32/SHA-256
    Verify {
        /// Input .pgn file
        input: PathBuf,
    },
    /// Stream-decode a .pgn file directly into RAM and boot PureDOOM (zero disk I/O)
    Play {
        /// Input .pgn file containing a compressed DOOM WAD
        input: PathBuf,
        /// Headlessly boot PureDOOM, render a few frames in RAM, and exit (smoke test)
        #[arg(long)]
        headless: bool,
    },
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Pack {
            input,
            output,
            level,
            single_game,
        } => {
            let t0 = Instant::now();
            let raw = std::fs::read(&input)
                .with_context(|| format!("failed to read {}", input.display()))?;
            let in_sha = sha256_hex(&raw);

            let out_file = File::create(&output)
                .with_context(|| format!("failed to create {}", output.display()))?;
            let mut writer = BufWriter::with_capacity(512 * 1024, out_file);

            if single_game {
                let (meta, plies) = encode_to_pgn_single_game(&raw, level, &mut writer)?;
                writer.flush()?;
                println!(
                    "Packed {} bytes -> {} bytes zstd (CRC32 0x{:08X}) into 1 metadata game + 1 game of {} plies -> {} ({:.2?})",
                    meta.uncompressed_len,
                    meta.compressed_len,
                    meta.crc32_compressed,
                    plies,
                    output.display(),
                    t0.elapsed()
                );
            } else {
                let (meta, games) = encode_to_pgn_chunked(&raw, level, &mut writer)?;
                writer.flush()?;
                println!(
                    "Packed {} bytes -> {} bytes zstd (CRC32 0x{:08X}) into {} PGN games (16 plies/chunk) -> {} ({:.2?})",
                    meta.uncompressed_len,
                    meta.compressed_len,
                    meta.crc32_compressed,
                    games,
                    output.display(),
                    t0.elapsed()
                );
            }
            println!("Input SHA-256: {in_sha}");
        }

        Commands::Unpack { input, output } => {
            let t0 = Instant::now();
            let in_file = File::open(&input)
                .with_context(|| format!("failed to open {}", input.display()))?;
            let reader = BufReader::with_capacity(512 * 1024, in_file);

            let out_file = File::create(&output)
                .with_context(|| format!("failed to create {}", output.display()))?;
            let mut writer = BufWriter::with_capacity(512 * 1024, out_file);

            let meta = decode_pgn_streaming(reader, &mut writer)?;
            writer.flush()?;

            let mode_name = if meta.mode == MODE_CHUNKED_16 {
                "chunked-16"
            } else {
                "single-game"
            };
            println!(
                "Unpacked {} bytes ({mode_name}, CRC32 0x{:08X} OK) -> {} ({:.2?})",
                meta.uncompressed_len,
                meta.crc32_compressed,
                output.display(),
                t0.elapsed()
            );
        }

        Commands::Verify { input } => {
            let t0 = Instant::now();
            let in_file = File::open(&input)
                .with_context(|| format!("failed to open {}", input.display()))?;
            let reader = BufReader::with_capacity(512 * 1024, in_file);

            let mut buf = Vec::new();
            let meta = decode_pgn_streaming(reader, &mut buf)?;
            let sha = sha256_hex(&buf);
            let mode_name = if meta.mode == MODE_CHUNKED_16 {
                "chunked-16"
            } else {
                "single-game"
            };
            println!(
                "OK: mode={mode_name}, magic=0x{:08X}, uncompressed={} bytes, compressed={} bytes, CRC32=0x{:08X} ({:.2?})",
                meta.magic,
                meta.uncompressed_len,
                meta.compressed_len,
                meta.crc32_compressed,
                t0.elapsed()
            );
            println!("SHA-256: {sha}");
        }

        Commands::Play { input, headless } => {
            let t0 = Instant::now();
            let in_file = File::open(&input)
                .with_context(|| format!("failed to open {}", input.display()))?;
            let reader = BufReader::with_capacity(512 * 1024, in_file);

            let mut wad = Vec::new();
            let meta = decode_pgn_streaming(reader, &mut wad)?;
            println!(
                "Decoded {} bytes from {} in RAM (CRC32 0x{:08X} OK, {:.2?})",
                meta.uncompressed_len,
                input.display(),
                meta.crc32_compressed,
                t0.elapsed()
            );
            if headless {
                let lit_pixels = doom_sys::verify_doom_headless_boot(&wad, 10)?;
                println!(
                    "Headless PureDOOM OK: opened in-memory WAD {} time(s), {} non-black pixels rendered (320x200 RGBA), {} write(s) blocked.",
                    doom_sys::wad_open_count(),
                    lit_pixels,
                    doom_sys::write_reject_count()
                );
            } else {
                doom_sys::run_doom_from_memory(&wad)?;
            }
        }
    }

    Ok(())
}
