use crate::single_game::{BitReader, BitWriter, SingleGameMoveState};
use crate::uci::{decode_mixed_radix_u32, fill_sorted_non_terminal_moves, UciKey, CHUNK_PLIES};
use crate::CodecError;
use pgn_reader::{RawTag, Reader, SanPlus, Skip, Visitor};
use shakmaty::san::SanPlus as ShakmatySanPlus;
use shakmaty::{Chess, Move, Position};
use std::io::{Read, Write};
use std::ops::ControlFlow;

pub const MAGIC: u32 = 0x444F_4F4D; // "DOOM"
pub const MODE_CHUNKED_16: u32 = 1;
pub const MODE_SINGLE_GAME: u32 = 2;
pub const METADATA_BYTES: usize = 28;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PayloadMeta {
    pub magic: u32,
    pub mode: u32,
    pub uncompressed_len: u64,
    pub compressed_len: u64,
    pub crc32_compressed: u32,
}

impl PayloadMeta {
    pub fn to_bytes(self) -> [u8; METADATA_BYTES] {
        let mut out = [0u8; METADATA_BYTES];
        out[0..4].copy_from_slice(&self.magic.to_be_bytes());
        out[4..8].copy_from_slice(&self.mode.to_be_bytes());
        out[8..16].copy_from_slice(&self.uncompressed_len.to_be_bytes());
        out[16..24].copy_from_slice(&self.compressed_len.to_be_bytes());
        out[24..28].copy_from_slice(&self.crc32_compressed.to_be_bytes());
        out
    }

    pub fn from_bytes(bytes: &[u8; METADATA_BYTES]) -> Result<Self, CodecError> {
        let magic = u32::from_be_bytes(bytes[0..4].try_into().unwrap());
        if magic != MAGIC {
            return Err(CodecError::InvalidMagic {
                expected: MAGIC,
                actual: magic,
            });
        }
        let mode = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
        if mode != MODE_CHUNKED_16 && mode != MODE_SINGLE_GAME {
            return Err(CodecError::UnsupportedMode(mode));
        }
        let uncompressed_len = u64::from_be_bytes(bytes[8..16].try_into().unwrap());
        let compressed_len = u64::from_be_bytes(bytes[16..24].try_into().unwrap());
        let crc32_compressed = u32::from_be_bytes(bytes[24..28].try_into().unwrap());
        Ok(Self {
            magic,
            mode,
            uncompressed_len,
            compressed_len,
            crc32_compressed,
        })
    }
}

/// Tiny zero-dependency big-endian 256-bit unsigned integer for Game #1's 28-byte metadata.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct U256([u64; 4]); // little-endian limbs: [0] = least significant

impl U256 {
    fn from_be_28(bytes: &[u8; METADATA_BYTES]) -> Self {
        let mut padded = [0u8; 32];
        padded[4..32].copy_from_slice(bytes);
        let l3 = u64::from_be_bytes(padded[0..8].try_into().unwrap());
        let l2 = u64::from_be_bytes(padded[8..16].try_into().unwrap());
        let l1 = u64::from_be_bytes(padded[16..24].try_into().unwrap());
        let l0 = u64::from_be_bytes(padded[24..32].try_into().unwrap());
        Self([l0, l1, l2, l3])
    }

    fn to_be_28(self) -> Result<[u8; METADATA_BYTES], CodecError> {
        let mut padded = [0u8; 32];
        padded[0..8].copy_from_slice(&self.0[3].to_be_bytes());
        padded[8..16].copy_from_slice(&self.0[2].to_be_bytes());
        padded[16..24].copy_from_slice(&self.0[1].to_be_bytes());
        padded[24..32].copy_from_slice(&self.0[0].to_be_bytes());
        if padded[0..4] != [0, 0, 0, 0] {
            return Err(CodecError::DecodeOverflow);
        }
        let mut out = [0u8; METADATA_BYTES];
        out.copy_from_slice(&padded[4..32]);
        Ok(out)
    }

    fn is_zero(&self) -> bool {
        self.0[0] == 0 && self.0[1] == 0 && self.0[2] == 0 && self.0[3] == 0
    }

    fn div_rem_usize(&mut self, divisor: usize) -> usize {
        let d = divisor as u128;
        let mut rem: u128 = 0;
        for limb in self.0.iter_mut().rev() {
            let cur = (rem << 64) | (*limb as u128);
            *limb = (cur / d) as u64;
            rem = cur % d;
        }
        rem as usize
    }

    fn mul_add_usize(&mut self, mul: usize, add: usize) -> Result<(), CodecError> {
        let m = mul as u128;
        let mut carry = add as u128;
        for limb in &mut self.0 {
            let cur = (*limb as u128) * m + carry;
            *limb = cur as u64;
            carry = cur >> 64;
        }
        if carry != 0 {
            return Err(CodecError::DecodeOverflow);
        }
        Ok(())
    }
}

/// Encodes Game #1 metadata solely as a valid chess game starting from `Chess::default()`.
pub fn encode_metadata_game(meta: PayloadMeta) -> Result<Vec<Move>, CodecError> {
    let mut val = U256::from_be_28(&meta.to_bytes());
    let mut pos = Chess::default();
    let mut scratch = Vec::with_capacity(64);
    let mut moves = Vec::with_capacity(64);

    while !val.is_zero() {
        fill_sorted_non_terminal_moves(&pos, &mut scratch);
        let k = scratch.len();
        if k == 0 {
            return Err(CodecError::DeadEnd);
        }
        let idx = val.div_rem_usize(k);
        let mv = scratch[idx].1;
        moves.push(mv);
        pos.play_unchecked(mv);
    }

    Ok(moves)
}

/// Decodes Game #1 metadata from forward-ordered `(digit, radix)` pairs.
pub fn decode_metadata_digits(digits: &[(usize, usize)]) -> Result<PayloadMeta, CodecError> {
    let mut val = U256::default();
    for &(idx, radix) in digits.iter().rev() {
        val.mul_add_usize(radix, idx)?;
    }
    let bytes = val.to_be_28()?;
    PayloadMeta::from_bytes(&bytes)
}

fn write_str_headers<W: Write>(
    writer: &mut W,
    event: &str,
    round: usize,
) -> std::io::Result<()> {
    writeln!(writer, "[Event \"{event}\"]")?;
    writeln!(writer, "[Site \"PureDOOM-RAM\"]")?;
    writeln!(writer, "[Date \"2026.12.30\"]")?;
    writeln!(writer, "[Round \"{round}\"]")?;
    writeln!(writer, "[White \"Encoder\"]")?;
    writeln!(writer, "[Black \"Decoder\"]")?;
    writeln!(writer, "[Result \"*\"]")?;
    writeln!(writer)
}

fn write_san_movetext<W: Write>(writer: &mut W, moves: &[Move]) -> std::io::Result<()> {
    let mut pos = Chess::default();
    let mut col = 0usize;
    for (ply, &mv) in moves.iter().enumerate() {
        let san = ShakmatySanPlus::from_move(pos.clone(), mv);
        pos.play_unchecked(mv);
        let token = if ply % 2 == 0 {
            format!("{}. {}", ply / 2 + 1, san)
        } else {
            san.to_string()
        };
        if col == 0 {
            writer.write_all(token.as_bytes())?;
            col = token.len();
        } else if col + 1 + token.len() > 80 {
            writer.write_all(b"\n")?;
            writer.write_all(token.as_bytes())?;
            col = token.len();
        } else {
            writer.write_all(b" ")?;
            writer.write_all(token.as_bytes())?;
            col += 1 + token.len();
        }
    }
    if col == 0 {
        writeln!(writer, "*")?;
    } else if col + 2 > 80 {
        writeln!(writer, "\n*")?;
    } else {
        writeln!(writer, " *")?;
    }
    writeln!(writer)
}

/// Encodes `raw` into a 100% spec-compliant PGN using parallel 16-ply mini-games (Stage 2 + Stage 4).
pub fn encode_to_pgn_chunked<W: Write>(
    raw: &[u8],
    level: i32,
    writer: &mut W,
) -> Result<(PayloadMeta, usize), CodecError> {
    let compressed = zstd::bulk::compress(raw, level)?;
    let crc32_compressed = crc32fast::hash(&compressed);
    let meta = PayloadMeta {
        magic: MAGIC,
        mode: MODE_CHUNKED_16,
        uncompressed_len: raw.len() as u64,
        compressed_len: compressed.len() as u64,
        crc32_compressed,
    };

    // Game #1: metadata
    let meta_moves = encode_metadata_game(meta)?;
    write_str_headers(writer, "DOOM Metadata", 1)?;
    write_san_movetext(writer, &meta_moves)?;

    // Games #2..N: parallel 16-ply chunks
    let chunks = crate::uci::encode_bytes_to_chunks_parallel(&compressed)?;
    for (i, chunk) in chunks.iter().enumerate() {
        let chunk_num = i + 1;
        write_str_headers(writer, &format!("DOOM Chunk #{chunk_num}"), i + 2)?;
        write_san_movetext(writer, chunk)?;
    }

    Ok((meta, chunks.len() + 1))
}

/// Encodes `raw` into a PGN with Game #1 metadata and Game #2 as a single continuous chess game.
pub fn encode_to_pgn_single_game<W: Write>(
    raw: &[u8],
    level: i32,
    writer: &mut W,
) -> Result<(PayloadMeta, u64), CodecError> {
    let compressed = zstd::bulk::compress(raw, level)?;
    let crc32_compressed = crc32fast::hash(&compressed);
    let meta = PayloadMeta {
        magic: MAGIC,
        mode: MODE_SINGLE_GAME,
        uncompressed_len: raw.len() as u64,
        compressed_len: compressed.len() as u64,
        crc32_compressed,
    };

    // Game #1: metadata
    let meta_moves = encode_metadata_game(meta)?;
    write_str_headers(writer, "DOOM Metadata", 1)?;
    write_san_movetext(writer, &meta_moves)?;

    // Game #2: continuous single game with dynamic bit-packing
    write_str_headers(writer, "DOOM Single Game", 2)?;
    let mut state = SingleGameMoveState::new();
    let mut reader = BitReader::new(&compressed);
    let total_bits = compressed.len() as u64 * 8;
    let mut col = 0usize;
    let mut ply: u64 = 0;

    while reader.bits_read() < total_bits {
        let (k, bits) = state.prepare_candidates()?;
        let idx = if bits == 0 {
            0
        } else {
            reader.read_bits(bits) as usize
        };
        debug_assert!(idx < k);
        let mv = state.move_at(idx);
        let san = ShakmatySanPlus::from_move(state.position().clone(), mv);
        state.play(mv);

        let token = if ply % 2 == 0 {
            format!("{}. {}", ply / 2 + 1, san)
        } else {
            san.to_string()
        };
        if col == 0 {
            writer.write_all(token.as_bytes())?;
            col = token.len();
        } else if col + 1 + token.len() > 80 {
            writer.write_all(b"\n")?;
            writer.write_all(token.as_bytes())?;
            col = token.len();
        } else {
            writer.write_all(b" ")?;
            writer.write_all(token.as_bytes())?;
            col += 1 + token.len();
        }
        ply += 1;
    }

    if col == 0 {
        writeln!(writer, "*")?;
    } else if col + 2 > 80 {
        writeln!(writer, "\n*")?;
    } else {
        writeln!(writer, " *")?;
    }
    writeln!(writer)?;

    Ok((meta, ply))
}

struct CountingWriter<W> {
    inner: W,
    count: u64,
}

impl<W: Write> CountingWriter<W> {
    fn new(inner: W) -> Self {
        Self { inner, count: 0 }
    }
}

impl<W: Write> Write for CountingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.count += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

struct PgnStreamVisitor<W: Write> {
    game_index: usize,
    meta: Option<PayloadMeta>,
    pos: Chess,
    scratch: Vec<(UciKey, Move)>,
    meta_digits: Vec<(usize, usize)>,
    chunk_digits: [(usize, usize); CHUNK_PLIES],
    chunk_ply: usize,
    single_state: SingleGameMoveState,
    bit_writer: BitWriter,
    crc: crc32fast::Hasher,
    compressed_written: u64,
    zstd_decoder: Option<zstd::stream::write::Decoder<'static, CountingWriter<W>>>,
    zstd_error: Option<std::io::Error>,
    error: Option<CodecError>,
    writer_slot: Option<W>,
}

impl<W: Write> PgnStreamVisitor<W> {
    fn new(writer: W) -> Self {
        Self {
            game_index: 0,
            meta: None,
            pos: Chess::default(),
            scratch: Vec::with_capacity(64),
            meta_digits: Vec::with_capacity(64),
            chunk_digits: [(0, 0); CHUNK_PLIES],
            chunk_ply: 0,
            single_state: SingleGameMoveState::new(),
            bit_writer: BitWriter::new(),
            crc: crc32fast::Hasher::new(),
            compressed_written: 0,
            zstd_decoder: None,
            zstd_error: None,
            error: None,
            writer_slot: Some(writer),
        }
    }

    fn fail(&mut self, err: CodecError) -> ControlFlow<()> {
        self.error = Some(err);
        ControlFlow::Break(())
    }

    fn emit_compressed_bytes(&mut self, bytes: &[u8]) -> Result<(), CodecError> {
        let meta = self.meta.ok_or(CodecError::MissingMetadata)?;
        let remaining = meta.compressed_len.saturating_sub(self.compressed_written);
        let take = remaining.min(bytes.len() as u64) as usize;
        if take > 0 {
            self.crc.update(&bytes[..take]);
            self.compressed_written += take as u64;
            if self.zstd_error.is_none() {
                let dec = self
                    .zstd_decoder
                    .as_mut()
                    .ok_or(CodecError::MissingMetadata)?;
                if let Err(e) = dec.write_all(&bytes[..take]) {
                    self.zstd_error = Some(e);
                }
            }
        }
        Ok(())
    }

    fn ensure_decoder(&mut self) -> Result<(), CodecError> {
        if self.zstd_decoder.is_none() {
            let w = self.writer_slot.take().ok_or(CodecError::MissingMetadata)?;
            let dec = zstd::stream::write::Decoder::new(CountingWriter::new(w))?;
            self.zstd_decoder = Some(dec);
        }
        Ok(())
    }
}

impl<W: Write> Visitor for PgnStreamVisitor<W> {
    type Tags = ();
    type Movetext = ();
    type Output = ();

    fn begin_tags(&mut self) -> ControlFlow<Self::Output, Self::Tags> {
        ControlFlow::Continue(())
    }

    fn tag(
        &mut self,
        _tags: &mut Self::Tags,
        _name: &[u8],
        _value: RawTag<'_>,
    ) -> ControlFlow<Self::Output> {
        ControlFlow::Continue(())
    }

    fn begin_movetext(&mut self, _tags: Self::Tags) -> ControlFlow<Self::Output, Self::Movetext> {
        self.game_index += 1;
        self.pos = Chess::default();
        self.chunk_ply = 0;
        if self.game_index == 1 {
            self.meta_digits.clear();
        } else if let Some(meta) = self.meta {
            if meta.mode == MODE_SINGLE_GAME {
                self.single_state.reset();
                self.bit_writer.reset();
            }
        }
        ControlFlow::Continue(())
    }

    fn san(&mut self, _movetext: &mut Self::Movetext, san_plus: SanPlus) -> ControlFlow<Self::Output> {
        if self.game_index == 1 {
            let mv = match san_plus.san.to_move(&self.pos) {
                Ok(m) => m,
                Err(e) => return self.fail(CodecError::PgnError(format!("metadata SAN: {e}"))),
            };
            fill_sorted_non_terminal_moves(&self.pos, &mut self.scratch);
            let k = self.scratch.len();
            let idx = match self.scratch.iter().position(|(_, m)| *m == mv) {
                Some(i) => i,
                None => {
                    return self.fail(CodecError::IllegalOrFilteredMove {
                        ply: self.meta_digits.len(),
                    })
                }
            };
            self.meta_digits.push((idx, k));
            self.pos.play_unchecked(mv);
            return ControlFlow::Continue(());
        }

        let meta = match self.meta {
            Some(m) => m,
            None => return self.fail(CodecError::MissingMetadata),
        };

        if meta.mode == MODE_CHUNKED_16 {
            if self.chunk_ply >= CHUNK_PLIES {
                return self.fail(CodecError::InvalidChunkLength {
                    expected: CHUNK_PLIES,
                    actual: self.chunk_ply + 1,
                });
            }
            let mv = match san_plus.san.to_move(&self.pos) {
                Ok(m) => m,
                Err(e) => return self.fail(CodecError::PgnError(format!("chunk SAN: {e}"))),
            };
            fill_sorted_non_terminal_moves(&self.pos, &mut self.scratch);
            let k = self.scratch.len();
            let idx = match self.scratch.iter().position(|(_, m)| *m == mv) {
                Some(i) => i,
                None => {
                    return self.fail(CodecError::IllegalOrFilteredMove {
                        ply: self.chunk_ply,
                    })
                }
            };
            self.chunk_digits[self.chunk_ply] = (idx, k);
            self.chunk_ply += 1;
            self.pos.play_unchecked(mv);
        } else if meta.mode == MODE_SINGLE_GAME {
            let mv = match san_plus.san.to_move(self.single_state.position()) {
                Ok(m) => m,
                Err(e) => return self.fail(CodecError::PgnError(format!("single-game SAN: {e}"))),
            };
            let (_k, bits) = match self.single_state.prepare_candidates() {
                Ok(v) => v,
                Err(e) => return self.fail(e),
            };
            let idx = match self.single_state.index_of(mv) {
                Some(i) => i,
                None => return self.fail(CodecError::IllegalOrFilteredMove { ply: 0 }),
            };
            self.single_state.play(mv);
            if bits > 0 {
                self.bit_writer.write_bits(idx as u64, bits);
                let mut byte_buf = [0u8; 8];
                let n = self.bit_writer.drain_bytes(&mut byte_buf);
                if n > 0 {
                    if let Err(e) = self.emit_compressed_bytes(&byte_buf[..n]) {
                        return self.fail(e);
                    }
                }
            }
        }

        ControlFlow::Continue(())
    }

    fn begin_variation(
        &mut self,
        _movetext: &mut Self::Movetext,
    ) -> ControlFlow<Self::Output, Skip> {
        ControlFlow::Continue(Skip(true))
    }

    fn end_game(&mut self, _movetext: Self::Movetext) -> Self::Output {
        if self.game_index == 1 {
            match decode_metadata_digits(&self.meta_digits) {
                Ok(meta) => {
                    self.meta = Some(meta);
                    if let Err(e) = self.ensure_decoder() {
                        self.error = Some(e);
                    }
                }
                Err(e) => self.error = Some(e),
            }
            return;
        }

        if let Some(meta) = self.meta {
            if meta.mode == MODE_CHUNKED_16 {
                if self.chunk_ply != CHUNK_PLIES {
                    self.error = Some(CodecError::InvalidChunkLength {
                        expected: CHUNK_PLIES,
                        actual: self.chunk_ply,
                    });
                    return;
                }
                match decode_mixed_radix_u32(&self.chunk_digits) {
                    Ok(word) => {
                        let bytes = word.to_le_bytes();
                        if let Err(e) = self.emit_compressed_bytes(&bytes) {
                            self.error = Some(e);
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
            } else if meta.mode == MODE_SINGLE_GAME {
                // Any leftover < 8 bits are padding bits after compressed_len bytes.
            }
        }
    }
}

/// Streams a PGN from `reader` in O(1) RAM using `pgn-reader`, verifies magic + CRC32 + lengths,
/// and writes the decompressed payload to `writer`.
pub fn decode_pgn_streaming<R: Read, W: Write>(
    reader: R,
    writer: W,
) -> Result<PayloadMeta, CodecError> {
    let mut pgn_reader = Reader::new(reader);
    let mut visitor = PgnStreamVisitor::new(writer);

    while pgn_reader
        .read_game(&mut visitor)
        .map_err(|e| CodecError::PgnError(e.to_string()))?
        .is_some()
    {
        if visitor.error.is_some() {
            break;
        }
    }

    if let Some(err) = visitor.error {
        return Err(err);
    }

    let meta = visitor.meta.ok_or(CodecError::MissingMetadata)?;

    if visitor.compressed_written != meta.compressed_len {
        return Err(CodecError::CompressedLengthMismatch {
            expected: meta.compressed_len,
            actual: visitor.compressed_written,
        });
    }

    let actual_crc = visitor.crc.finalize();
    if actual_crc != meta.crc32_compressed {
        return Err(CodecError::CrcMismatch {
            expected: meta.crc32_compressed,
            actual: actual_crc,
        });
    }

    if let Some(io_err) = visitor.zstd_error {
        return Err(CodecError::Io(io_err));
    }

    let mut dec = visitor.zstd_decoder.ok_or(CodecError::MissingMetadata)?;
    dec.flush()?;
    let counting = dec.finish()?;
    if counting.count != meta.uncompressed_len {
        return Err(CodecError::UncompressedLengthMismatch {
            expected: meta.uncompressed_len,
            actual: counting.count,
        });
    }

    Ok(meta)
}
