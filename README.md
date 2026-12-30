# ChessDOOM

**Boot DOOM directly from legal chess games.**

ChessDOOM compresses arbitrary binaries (such as `DOOM1.WAD` or `freedoom1.wad`) with `zstd`, encodes every byte — including the magic header, lengths, and CRC32 — into 100% spec-compliant PGN chess notation, stream-decodes it in `O(1)` RAM, and runs [PureDOOM](https://github.com/Daivuk/PureDOOM) straight from memory with zero disk I/O.

```
DOOM1.WAD ──► zstd ──► mixed-radix (shakmaty) ──► valid .pgn (SAN + STR headers)
                                                           │
320×200 RGBA (minifb) ◄── PureDOOM (RAM VFS) ◄── pgn-reader stream + CRC32
```

---

## Proof of Concept

Encoded end-to-end with open-source **Freedoom v0.13.0** (`freedoom1.wad`, SHA-256 `7323bcc1...703d`):

| Metric | Result |
| --- | --- |
| Input IWAD | 28,795,076 bytes (27.5 MB) |
| Compressed (`zstd`) | 9,705,759 bytes |
| PGN output | 542 MB across **2,426,441 legal games** (~38.8M plies) |
| Pack time (`rayon`) | **26.49 s** (~91,600 games/sec) |
| Stream verify (`pgn-reader`) | **126.80 s** (`O(1)` RAM, exact CRC32 & SHA-256 match) |
| PureDOOM RAM boot (`--headless`) | **0.02 s** (10 frames rendered, zero disk writes) |

Every file starts with a real chess game that *is* the metadata header (`0x444F4F4D` / `"DOOM"`, mode, exact byte lengths, CRC32):

```pgn
[Event "DOOM Metadata"]
[Site "PureDOOM-RAM"]
[Date "2026.12.30"]
[Round "1"]
[White "Encoder"]
[Black "Decoder"]
[Result "*"]

1. g3 f6 2. Bg2 d6 3. c4 Bg4 4. Bxb7 h5 5. h3 Nh6 6. Bg2 Be6 7. b3 Bf7 8. Bf1
Na6 9. Nf3 Bg8 10. Qc2 Ng4 11. Rg1 c5 12. Qb2 Nh6 13. Qd4 f5 14. Qf6 Bh7
15. Qg6+ Bxg6 16. Ng5 Ng8 17. Ne4 Rc8 18. Rh1 Qa5 19. Ba3 Nb4 20. Nf6+ Nxf6
21. d3 e5 22. Bxb4 Rh6 23. Nd2 Qc7 24. Ba5 e4 25. Rd1 *
```

No custom PGN tags required. Every game uses the standard Seven Tag Roster and legal SAN movetext with proper check symbols (`+`).

---

## Key Engineering Details

- **Zero edge-case traps**: Each `u32` chunk maps to exactly 16 plies from `Chess::default()` (`20^16 > 2^69`), excluding checkmate/stalemate (`!next.is_game_over()`), sorted lexicographically by UCI. Decoded with reverse `u128` mixed-radix folding.
- **True streaming decoder**: `pgn-reader` parses move-by-move in `O(1)` RAM into a running CRC32 hasher and `zstd` decoder, stripping trailing chunk padding cleanly. Tampering with any move triggers a CRC32 mismatch before execution.
- **Zero-disk PureDOOM**: Overrides `doom_set_file_io` to serve the WAD slice from RAM, auto-detects `doom1.wad` / `doom.wad` / `doomu.wad` / `doom2.wad` from the lump directory, rejects all write/append calls, and uses `setjmp`/`longjmp` to catch `doom_exit` safely.
- **Parallel & Single-Game modes**: Chunk encoding runs in parallel via `rayon`. Passing `--single-game` encodes the entire payload into one continuous game using linear-time dynamic bit-packing (`floor(log2(k))` bits/ply) with pawn/capture resets when `halfmoves() >= 80` and 1-ply mate-in-1 avoidance.

---

## Quick Start

### Build

```powershell
.\build.ps1          # release build
.\build.ps1 -Test    # run full workspace test suite
```

*(On Windows paths with non-ASCII characters, `build.ps1` sets an ASCII `CARGO_TARGET_DIR` for GNU `ld` and adds `C:\msys64\ucrt64\bin` to `PATH`.)*

### Run

```bash
# Pack a WAD (or any binary) into a spec-compliant PGN
chessdoom pack DOOM1.WAD -o doom.pgn

# Pack into a single continuous chess game instead of 16-ply chunks
chessdoom pack DOOM1.WAD -o doom_single.pgn --single-game

# Stream-verify magic bytes, CRC32, and lengths in O(1) RAM
chessdoom verify doom.pgn

# Restore the original file bit-for-bit
chessdoom unpack doom.pgn -o restored.wad

# Decode directly into RAM and boot PureDOOM
chessdoom play doom.pgn

# Headless smoke test (boot from RAM, render 10 frames, exit)
chessdoom play doom.pgn --headless
```

Stage 1 standalone UCI tools are also included:

```bash
encoder input.bin -o test.uci
decoder test.uci -o restored.bin
```

**Controls:** Arrow keys to move/turn, `Ctrl` to fire, `Space` to use/open doors, `Shift` to run, `1`–`7` for weapons, `Esc`/`Enter` for menu.

---

## Workspace Layout

```
crates/codec       Core library: UCI codec, PGN formatter, pgn-reader stream, single-game mode
crates/doom-sys    PureDOOM C wrapper (in-memory WAD VFS) + minifb display/input backend
crates/chessdoom   Unified CLI (pack, unpack, verify, play)
crates/encoder     Stage 1 standalone UCI encoder
crates/decoder     Stage 1 standalone UCI decoder
vendor/PureDOOM.h  Single-header PureDOOM engine port
```

---

## Architecture & Limits

- **Data-Only PGN**: `chessdoom` embeds the PureDOOM engine; the `.pgn` file holds the entire compressed WAD (levels, textures, sprites, audio).
- **Single-Game 50-move rule**: A legal chess game allows at most ~110 total halfmove-clock resets (pawn pushes + captures), so `--single-game` resets while possible and then continues with strictly legal, non-terminal moves for multi-million-ply payloads.

---

## License

Original source code is licensed under the [Apache License, Version 2.0](LICENSE) (see [NOTICE](NOTICE)).

`vendor/PureDOOM.h` is **not** covered by Apache-2.0; it is distributed under the DOOM Source Code License (Copyright © 1993–1996 id Software, Inc.).
