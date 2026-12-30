use crate::CodecError;
use rayon::prelude::*;
use shakmaty::uci::UciMove;
use shakmaty::{CastlingMode, Chess, Move, Position};
use std::io::{BufRead, Write};

pub const CHUNK_PLIES: usize = 16;

/// Stack-allocated UCI move key for zero-allocation lexicographical sorting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct UciKey {
    bytes: [u8; 5],
    len: u8,
}

impl UciKey {
    #[inline]
    pub fn from_move(mv: Move) -> Self {
        let uci = mv.to_uci(CastlingMode::Standard);
        let mut bytes = [0u8; 5];
        let uci_str = uci.to_string();
        let src = uci_str.as_bytes();
        let len = src.len().min(5);
        bytes[..len].copy_from_slice(&src[..len]);
        Self {
            bytes,
            len: len as u8,
        }
    }

    #[inline]
    pub fn from_move_fast(mv: Move) -> Self {
        let mut bytes = [0u8; 5];
        let mut len = 4u8;
        match mv {
            Move::Normal {
                from,
                to,
                promotion,
                ..
            } => {
                bytes[0] = b'a' + u8::from(from.file());
                bytes[1] = b'1' + u8::from(from.rank());
                bytes[2] = b'a' + u8::from(to.file());
                bytes[3] = b'1' + u8::from(to.rank());
                if let Some(role) = promotion {
                    bytes[4] = role.char() as u8;
                    len = 5;
                }
            }
            Move::EnPassant { from, to } => {
                bytes[0] = b'a' + u8::from(from.file());
                bytes[1] = b'1' + u8::from(from.rank());
                bytes[2] = b'a' + u8::from(to.file());
                bytes[3] = b'1' + u8::from(to.rank());
            }
            Move::Castle { king, rook } => {
                let to_file = if rook.file() > king.file() {
                    b'g'
                } else {
                    b'c'
                };
                bytes[0] = b'a' + u8::from(king.file());
                bytes[1] = b'1' + u8::from(king.rank());
                bytes[2] = to_file;
                bytes[3] = b'1' + u8::from(king.rank());
            }
            Move::Put { role, to } => {
                bytes[0] = role.upper_char() as u8;
                bytes[1] = b'@';
                bytes[2] = b'a' + u8::from(to.file());
                bytes[3] = b'1' + u8::from(to.rank());
            }
        }
        Self { bytes, len }
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        // Safety: bytes are always ASCII UCI characters.
        std::str::from_utf8(&self.bytes[..self.len as usize]).unwrap()
    }
}

/// Generates all legal moves from `pos` that do not result in checkmate or stalemate,
/// sorted lexicographically by standard UCI string (e.g. `a2a3`, `a2a4`, ...).
pub fn fill_sorted_non_terminal_moves(pos: &Chess, out: &mut Vec<(UciKey, Move)>) {
    out.clear();
    let legal = pos.legal_moves();
    out.reserve(legal.len());
    for mv in legal {
        let mut next = pos.clone();
        next.play_unchecked(mv);
        if !next.is_game_over() {
            out.push((UciKey::from_move_fast(mv), mv));
        }
    }
    out.sort_unstable_by(|a, b| a.0.cmp(&b.0));
}

/// Encodes a single `u32` into exactly 16 plies starting from `Chess::default()`.
pub fn encode_u32_chunk(mut value: u32, scratch: &mut Vec<(UciKey, Move)>) -> Result<[Move; CHUNK_PLIES], CodecError> {
    let mut pos = Chess::default();
    let mut out = [Move::EnPassant {
        from: shakmaty::Square::A1,
        to: shakmaty::Square::A1,
    }; CHUNK_PLIES];

    for slot in &mut out {
        fill_sorted_non_terminal_moves(&pos, scratch);
        let k = scratch.len();
        if k == 0 {
            return Err(CodecError::DeadEnd);
        }
        let idx = (value as usize) % k;
        value /= k as u32;
        let mv = scratch[idx].1;
        *slot = mv;
        pos.play_unchecked(mv);
    }

    if value != 0 {
        return Err(CodecError::ChunkOverflow {
            remaining: value,
            plies: CHUNK_PLIES,
        });
    }

    Ok(out)
}

/// Decodes a single 16-ply move sequence starting from `Chess::default()` back into its `u32`.
pub fn decode_u32_chunk(moves: &[Move], scratch: &mut Vec<(UciKey, Move)>) -> Result<u32, CodecError> {
    if moves.len() != CHUNK_PLIES {
        return Err(CodecError::InvalidChunkLength {
            expected: CHUNK_PLIES,
            actual: moves.len(),
        });
    }

    let mut pos = Chess::default();
    let mut digits = [(0usize, 0usize); CHUNK_PLIES];

    for (ply, &mv) in moves.iter().enumerate() {
        fill_sorted_non_terminal_moves(&pos, scratch);
        let k = scratch.len();
        let idx = scratch
            .iter()
            .position(|(_, m)| *m == mv)
            .ok_or(CodecError::IllegalOrFilteredMove { ply })?;
        digits[ply] = (idx, k);
        pos.play_unchecked(mv);
    }

    decode_mixed_radix_u32(&digits)
}

/// Reconstructs a `u32` from forward-ordered `(digit, radix)` pairs using reverse folding.
#[inline]
pub fn decode_mixed_radix_u32(digits: &[(usize, usize)]) -> Result<u32, CodecError> {
    let mut val: u128 = 0;
    for &(idx, radix) in digits.iter().rev() {
        val = val
            .checked_mul(radix as u128)
            .and_then(|v| v.checked_add(idx as u128))
            .ok_or(CodecError::DecodeOverflow)?;
    }
    u32::try_from(val).map_err(|_| CodecError::DecodeOverflow)
}

/// Encodes arbitrary compressed bytes into parallel 16-ply chunks using `rayon`.
pub fn encode_bytes_to_chunks_parallel(bytes: &[u8]) -> Result<Vec<[Move; CHUNK_PLIES]>, CodecError> {
    bytes
        .par_chunks(4)
        .map_init(Vec::new, |scratch, chunk| {
            let mut word = [0u8; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            encode_u32_chunk(u32::from_le_bytes(word), scratch)
        })
        .collect()
}

/// Formats a 16-ply move slice as a single space-separated UCI line.
pub fn write_uci_line<W: Write>(writer: &mut W, moves: &[Move]) -> std::io::Result<()> {
    for (i, mv) in moves.iter().enumerate() {
        if i > 0 {
            writer.write_all(b" ")?;
        }
        let key = UciKey::from_move_fast(*mv);
        writer.write_all(key.as_str().as_bytes())?;
    }
    writer.write_all(b"\n")
}

/// Parses a single space-separated 16-ply UCI line into concrete `Move` values.
pub fn parse_uci_line(line: &str) -> Result<Vec<Move>, CodecError> {
    let mut pos = Chess::default();
    let mut moves = Vec::with_capacity(CHUNK_PLIES);
    for token in line.split_whitespace() {
        let uci: UciMove = token
            .parse()
            .map_err(|_| CodecError::InvalidUci(token.to_string()))?;
        let mv = uci
            .to_move(&pos)
            .map_err(|_| CodecError::InvalidUci(token.to_string()))?;
        pos.play_unchecked(mv);
        moves.push(mv);
    }
    Ok(moves)
}

/// Stage 1: Compresses `raw` with zstd and writes pure 16-ply UCI lines.
/// Line 1 stores the exact compressed payload length (`u32` LE), followed by payload `u32` chunks.
pub fn encode_raw_to_uci<W: Write>(raw: &[u8], level: i32, writer: &mut W) -> Result<(usize, usize), CodecError> {
    let compressed = zstd::bulk::compress(raw, level)?;
    let comp_len = u32::try_from(compressed.len())
        .map_err(|_| CodecError::DecodeOverflow)?;

    let mut scratch = Vec::with_capacity(64);
    let len_chunk = encode_u32_chunk(comp_len, &mut scratch)?;
    write_uci_line(writer, &len_chunk)?;

    let chunks = encode_bytes_to_chunks_parallel(&compressed)?;
    for chunk in &chunks {
        write_uci_line(writer, chunk)?;
    }

    Ok((compressed.len(), chunks.len() + 1))
}

/// Stage 1: Streams pure 16-ply UCI lines, strips trailing zero padding using Line 1 length,
/// and decompresses with zstd into `writer`.
pub fn decode_uci_to_writer<R: BufRead, W: Write>(reader: R, writer: W) -> Result<u64, CodecError> {
    let mut scratch = Vec::with_capacity(64);
    let mut lines = reader.lines();

    let first_line = lines.next().ok_or(CodecError::MissingMetadata)??;
    let len_moves = parse_uci_line(&first_line)?;
    let compressed_len = decode_u32_chunk(&len_moves, &mut scratch)? as u64;

    let mut decoder = zstd::stream::write::Decoder::new(writer)?;
    let mut bytes_written: u64 = 0;

    for line_res in lines {
        let line = line_res?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let moves = parse_uci_line(trimmed)?;
        let word = decode_u32_chunk(&moves, &mut scratch)?;
        let bytes = word.to_le_bytes();
        let remaining = compressed_len.saturating_sub(bytes_written);
        let take = remaining.min(4) as usize;
        if take > 0 {
            decoder.write_all(&bytes[..take])?;
            bytes_written += take as u64;
        }
    }

    if bytes_written != compressed_len {
        return Err(CodecError::CompressedLengthMismatch {
            expected: compressed_len,
            actual: bytes_written,
        });
    }

    decoder.flush()?;
    let _inner = decoder.finish()?;
    Ok(bytes_written)
}
