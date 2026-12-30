use thiserror::Error;

pub mod pgn;
pub mod single_game;
pub mod uci;

pub const DEFAULT_ZSTD_LEVEL: i32 = 3;

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("no legal non-terminal moves available")]
    DeadEnd,
    #[error("chunk overflow: remaining value {remaining} after {plies} plies")]
    ChunkOverflow { remaining: u32, plies: usize },
    #[error("expected {expected} plies in chunk, got {actual}")]
    InvalidChunkLength { expected: usize, actual: usize },
    #[error("illegal or filtered move encountered at ply {ply}")]
    IllegalOrFilteredMove { ply: usize },
    #[error("integer overflow while decoding mixed-radix sequence")]
    DecodeOverflow,
    #[error("invalid UCI move string: {0}")]
    InvalidUci(String),
    #[error("missing metadata game (Game #1) in PGN")]
    MissingMetadata,
    #[error("invalid magic bytes: expected 0x{expected:08X}, got 0x{actual:08X}")]
    InvalidMagic { expected: u32, actual: u32 },
    #[error("unsupported encoding mode: {0}")]
    UnsupportedMode(u32),
    #[error("CRC32 mismatch: expected 0x{expected:08X}, got 0x{actual:08X}")]
    CrcMismatch { expected: u32, actual: u32 },
    #[error("compressed length mismatch: expected {expected} bytes, got {actual} bytes")]
    CompressedLengthMismatch { expected: u64, actual: u64 },
    #[error("uncompressed length mismatch: expected {expected} bytes, got {actual} bytes")]
    UncompressedLengthMismatch { expected: u64, actual: u64 },
    #[error("PGN parse error: {0}")]
    PgnError(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
