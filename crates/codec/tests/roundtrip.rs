use chessdoom_codec::pgn::{
    decode_metadata_digits, decode_pgn_streaming, encode_metadata_game, encode_to_pgn_chunked,
    encode_to_pgn_single_game, PayloadMeta, MAGIC, MODE_CHUNKED_16, MODE_SINGLE_GAME,
};
use chessdoom_codec::uci::{
    decode_u32_chunk, decode_uci_to_writer, encode_raw_to_uci, encode_u32_chunk,
    fill_sorted_non_terminal_moves, UciKey, CHUNK_PLIES,
};
use shakmaty::fen::Fen;
use shakmaty::{CastlingMode, Chess, Position};
use std::io::Cursor;

fn pseudo_random_bytes(len: usize, seed: u64) -> Vec<u8> {
    let mut s = seed;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        out.push((s >> 33) as u8);
    }
    out
}

#[test]
fn uci_key_fast_matches_shakmaty_standard() {
    let fens = [
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        "4k3/P7/8/8/8/8/7p/4K3 w - - 0 1",
        "rnbqkbnr/ppp1pppp/8/3pP3/8/8/PPPP1PPP/RNBQKBNR w KQkq d6 0 2",
    ];
    for fen in fens {
        let pos: Chess = fen
            .parse::<Fen>()
            .unwrap()
            .into_position(CastlingMode::Standard)
            .unwrap();
        for mv in pos.legal_moves() {
            let fast = UciKey::from_move_fast(mv);
            let std_str = mv.to_uci(CastlingMode::Standard).to_string();
            assert_eq!(fast.as_str(), std_str, "mismatch on FEN {fen}");
        }
    }
}

#[test]
fn u32_chunk_roundtrip_boundaries() {
    let mut values = vec![
        0u32,
        1,
        2,
        19,
        20,
        21,
        399,
        400,
        65535,
        0x444F_4F4D,
        0xDEAD_BEEF,
        0x7FFF_FFFF,
        u32::MAX - 1,
        u32::MAX,
    ];
    let mut s = 0x1234_5678_9ABC_DEF0u64;
    for _ in 0..500 {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
        values.push((s >> 32) as u32);
    }

    let mut scratch = Vec::new();
    for val in values {
        let moves = encode_u32_chunk(val, &mut scratch).expect("encode chunk failed");
        assert_eq!(moves.len(), CHUNK_PLIES);
        // Verify no move ends the game early.
        let mut pos = Chess::default();
        for &mv in &moves {
            pos.play_unchecked(mv);
            assert!(!pos.is_game_over());
        }
        let decoded = decode_u32_chunk(&moves, &mut scratch).expect("decode chunk failed");
        assert_eq!(decoded, val, "roundtrip mismatch for 0x{val:08X}");
    }
}

#[test]
fn metadata_game_roundtrip() {
    let cases = [
        PayloadMeta {
            magic: MAGIC,
            mode: MODE_CHUNKED_16,
            uncompressed_len: 0,
            compressed_len: 0,
            crc32_compressed: 0,
        },
        PayloadMeta {
            magic: MAGIC,
            mode: MODE_SINGLE_GAME,
            uncompressed_len: 4_196_020,
            compressed_len: 1_750_123,
            crc32_compressed: 0xCAFE_BABE,
        },
        PayloadMeta {
            magic: MAGIC,
            mode: MODE_CHUNKED_16,
            uncompressed_len: u64::MAX,
            compressed_len: u64::MAX,
            crc32_compressed: u32::MAX,
        },
    ];

    let mut scratch = Vec::new();
    for meta in cases {
        let moves = encode_metadata_game(meta).expect("encode meta failed");
        let mut pos = Chess::default();
        let mut digits = Vec::with_capacity(moves.len());
        for mv in moves {
            fill_sorted_non_terminal_moves(&pos, &mut scratch);
            let idx = scratch.iter().position(|(_, m)| *m == mv).unwrap();
            digits.push((idx, scratch.len()));
            pos.play_unchecked(mv);
        }
        let decoded = decode_metadata_digits(&digits).expect("decode meta failed");
        assert_eq!(decoded, meta);
    }
}

#[test]
fn stage1_uci_roundtrip_various_lengths() {
    for len in [0usize, 1, 2, 3, 4, 5, 17, 1024, 32_768] {
        let input = pseudo_random_bytes(len, 42 + len as u64);
        let mut uci_buf = Vec::new();
        encode_raw_to_uci(&input, 3, &mut uci_buf).unwrap();

        let mut output = Vec::new();
        decode_uci_to_writer(Cursor::new(&uci_buf), &mut output).unwrap();
        assert_eq!(output, input, "UCI roundtrip mismatch for len={len}");
    }
}

#[test]
fn stage2_pgn_chunked_roundtrip_and_crc_detection() {
    for len in [0usize, 1, 3, 4, 5, 128, 16_384] {
        let input = pseudo_random_bytes(len, 99 + len as u64);
        let mut pgn_buf = Vec::new();
        let (meta, games) = encode_to_pgn_chunked(&input, 3, &mut pgn_buf).unwrap();
        assert!(games >= 2);
        let pgn_str = String::from_utf8(pgn_buf.clone()).unwrap();
        assert!(pgn_str.contains("[Event \"DOOM Metadata\"]"));
        assert!(pgn_str.contains("[Event \"DOOM Chunk #1\"]"));
        assert!(pgn_str.contains("[Result \"*\"]"));

        let mut output = Vec::new();
        let decoded_meta = decode_pgn_streaming(Cursor::new(&pgn_buf), &mut output).unwrap();
        assert_eq!(decoded_meta, meta);
        assert_eq!(output, input, "PGN chunked roundtrip mismatch for len={len}");
    }

    // Corrupt a move in Game #2 and verify decoder rejects it.
    let input = pseudo_random_bytes(256, 777);
    let mut pgn_buf = Vec::new();
    encode_to_pgn_chunked(&input, 3, &mut pgn_buf).unwrap();
    let mut pgn_text = String::from_utf8(pgn_buf).unwrap();
    let marker = "[Event \"DOOM Chunk #1\"]";
    let start = pgn_text.find(marker).unwrap();
    let move_pos = pgn_text[start..].find("1. ").unwrap() + start + 3;
    // Flip first move to a different legal pawn move.
    let first_token_end = pgn_text[move_pos..].find(' ').unwrap() + move_pos;
    let orig = &pgn_text[move_pos..first_token_end];
    let replacement = if orig == "a3" { "a4" } else { "a3" };
    pgn_text.replace_range(move_pos..first_token_end, replacement);

    let mut out = Vec::new();
    let err = decode_pgn_streaming(Cursor::new(pgn_text.as_bytes()), &mut out)
        .expect_err("corrupted PGN must fail verification");
    let msg = err.to_string();
    assert!(
        msg.contains("CRC32 mismatch") || msg.contains("overflow"),
        "unexpected error message: {msg}"
    );
}

#[test]
fn stage4_pgn_single_game_roundtrip() {
    for len in [0usize, 1, 3, 4, 5, 128, 4096] {
        let input = pseudo_random_bytes(len, 1337 + len as u64);
        let mut pgn_buf = Vec::new();
        let (meta, _plies) = encode_to_pgn_single_game(&input, 3, &mut pgn_buf).unwrap();
        let pgn_str = String::from_utf8(pgn_buf.clone()).unwrap();
        assert!(pgn_str.contains("[Event \"DOOM Metadata\"]"));
        assert!(pgn_str.contains("[Event \"DOOM Single Game\"]"));

        let mut output = Vec::new();
        let decoded_meta = decode_pgn_streaming(Cursor::new(&pgn_buf), &mut output).unwrap();
        assert_eq!(decoded_meta, meta);
        assert_eq!(output, input, "single-game roundtrip mismatch for len={len}");
    }
}
