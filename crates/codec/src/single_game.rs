use crate::uci::UciKey;
use crate::CodecError;
use shakmaty::{Chess, Move, Position, Role};

/// Start preferring pawn-push or capture resets at 40 full moves (80 halfmoves)
/// to stay below the 50-move rule as long as resetting moves exist.
const FIFTY_MOVE_RESET_THRESHOLD: u32 = 80;

/// Maintains position state and deterministic candidate move list for `--single-game`.
pub struct SingleGameMoveState {
    pos: Chess,
    candidates: Vec<(UciKey, Move)>,
}

impl Default for SingleGameMoveState {
    fn default() -> Self {
        Self::new()
    }
}

impl SingleGameMoveState {
    pub fn new() -> Self {
        Self {
            pos: Chess::default(),
            candidates: Vec::with_capacity(64),
        }
    }

    pub fn reset(&mut self) {
        self.pos = Chess::default();
        self.candidates.clear();
    }

    #[inline]
    pub fn position(&self) -> &Chess {
        &self.pos
    }

    #[inline]
    pub fn move_at(&self, idx: usize) -> Move {
        self.candidates[idx].1
    }

    #[inline]
    pub fn index_of(&self, mv: Move) -> Option<usize> {
        self.candidates.iter().position(|(_, m)| *m == mv)
    }

    #[inline]
    pub fn play(&mut self, mv: Move) {
        self.pos.play_unchecked(mv);
    }

    /// Computes sorted candidate moves and returns `(branching_factor, bits_per_ply)`.
    ///
    /// Safety guarantees:
    /// 1. Filters out checkmate/stalemate (`!next.is_game_over()`).
    /// 2. Prefers moves that have at least one non-game-over reply (prevents forced mate-in-1 traps).
    /// 3. When `pos.halfmoves() >= 80`, prefers pawn pushes or captures to reset the 50-move clock
    ///    (until all pawns/captures in the game are exhausted).
    /// 4. Sorts lexicographically by standard UCI string.
    /// 5. Uses `bits = floor(log2(k))` so `2^bits <= k` always holds with zero overflow.
    pub fn prepare_candidates(&mut self) -> Result<(usize, usize), CodecError> {
        let legal = self.pos.legal_moves();
        let need_reset = self.pos.halfmoves() >= FIFTY_MOVE_RESET_THRESHOLD;

        let mut safe_non_terminal: Vec<(UciKey, Move)> = Vec::with_capacity(legal.len());
        let mut any_non_terminal: Vec<(UciKey, Move)> = Vec::with_capacity(legal.len());

        for mv in legal {
            let mut next = self.pos.clone();
            next.play_unchecked(mv);
            if next.is_game_over() {
                continue;
            }
            let key = UciKey::from_move_fast(mv);
            any_non_terminal.push((key, mv));

            if has_non_terminal_reply(&next) {
                safe_non_terminal.push((key, mv));
            }
        }

        let chosen = if !safe_non_terminal.is_empty() {
            safe_non_terminal
        } else {
            any_non_terminal
        };

        if chosen.is_empty() {
            return Err(CodecError::DeadEnd);
        }

        self.candidates.clear();
        if need_reset {
            for &(key, mv) in &chosen {
                if mv.is_capture() || mv.role() == Role::Pawn {
                    self.candidates.push((key, mv));
                }
            }
        }
        if self.candidates.is_empty() {
            self.candidates.extend(chosen);
        }

        self.candidates.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let k = self.candidates.len();
        let bits = if k <= 1 {
            0
        } else {
            (usize::BITS - 1 - k.leading_zeros()) as usize
        };
        Ok((k, bits))
    }
}

/// Returns true as soon as one legal reply does not end the game in checkmate or stalemate.
#[inline]
fn has_non_terminal_reply(pos: &Chess) -> bool {
    for reply in pos.legal_moves() {
        let mut next = pos.clone();
        next.play_unchecked(reply);
        if !next.is_game_over() {
            return true;
        }
    }
    false
}

/// MSB-first bit reader over a byte slice that zero-pads past the end.
pub struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: u64,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    #[inline]
    pub fn bits_read(&self) -> u64 {
        self.bit_pos
    }

    pub fn read_bits(&mut self, count: usize) -> u64 {
        let mut val = 0u64;
        for _ in 0..count {
            let byte_idx = (self.bit_pos / 8) as usize;
            let bit_off = 7 - (self.bit_pos % 8);
            let bit = if byte_idx < self.data.len() {
                ((self.data[byte_idx] >> bit_off) & 1) as u64
            } else {
                0
            };
            val = (val << 1) | bit;
            self.bit_pos += 1;
        }
        val
    }
}

/// MSB-first streaming bit writer.
#[derive(Default)]
pub struct BitWriter {
    acc: u64,
    acc_bits: usize,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.acc = 0;
        self.acc_bits = 0;
    }

    pub fn write_bits(&mut self, value: u64, count: usize) {
        debug_assert!(count <= 32);
        let mask = if count == 64 {
            u64::MAX
        } else {
            (1u64 << count) - 1
        };
        self.acc = (self.acc << count) | (value & mask);
        self.acc_bits += count;
    }

    pub fn drain_bytes(&mut self, out: &mut [u8; 8]) -> usize {
        let mut n = 0;
        while self.acc_bits >= 8 && n < out.len() {
            self.acc_bits -= 8;
            out[n] = (self.acc >> self.acc_bits) as u8;
            if self.acc_bits == 0 {
                self.acc = 0;
            } else {
                self.acc &= (1u64 << self.acc_bits) - 1;
            }
            n += 1;
        }
        n
    }
}
