use vimmer_script::{
    BROWSER_VMA_BYTES, BROWSER_VMA_STROKES, MAGIC, Stroke, decode_vma, encode_strokes,
    validate_mint_vma,
};
fn stroke(x: i64, y: i64, u: i64, v: i64) -> Stroke {
    Stroke {
        start: [x, y],
        delta: [u, v],
    }
}
fn check(mut strokes: Vec<Stroke>) {
    strokes.sort_unstable();
    let bytes = encode_strokes(&strokes);
    assert_eq!(&bytes[..MAGIC.len()], MAGIC);
    assert_ne!(bytes[MAGIC.len()], 0, "expected compact geometry");
    assert_eq!(decode_vma(&bytes, strokes.len()).unwrap(), strokes);
    assert_eq!(
        decode_vma(&bytes, strokes.len() - 1),
        Err("too many strokes")
    );
    validate_mint_vma(&bytes, bytes.len(), strokes.len()).unwrap();
}

#[test]
fn span_extensions_and_row_predictors_restore_paint_order() {
    let mut spans = vec![];
    let mut x = 0;
    for (gap, len) in [
        (1, 0),
        (11, 14),
        (12, 15),
        (13, 16),
        (256, 0),
        (1000, 16385),
    ] {
        spans.push(stroke(x, 0, len, 0));
        x += len + gap;
    }
    for (y, x, len) in [
        (1, 2, 2),
        (2, 0, 0),
        (3, 16, 128),
        (4, 0, 0),
        (6, 15, 15),
        (9, 16, 16),
        (11, 32, 1),
    ] {
        spans.push(stroke(x, y, len, 0));
    }
    check(spans);
}

#[test]
fn vectors_pack_across_byte_boundaries_and_use_full_coordinates() {
    let max = i64::from(i32::MAX);
    check(vec![
        stroke(0, 0, 1, 1),
        stroke(1, 2, 1, -1),
        stroke(3, 0, 0, 32),
    ]);
    check(vec![
        stroke(0, max, max, -max),
        stroke(0, 0, max - 1, max),
        stroke(max, 0, 0, max),
    ]);
    check(vec![stroke(0, 0, 0, 0), stroke(max, max, 0, 0)]);
    let mut strokes: Vec<_> = (0..257)
        .map(|i| stroke(2 * i, i % 7, 1, 2 + i % 13))
        .collect();
    strokes.extend((0..256).map(|i| stroke(2 * i, 32, 1, 0)));
    check(strokes);
}

#[test]
fn boundaries_are_applied_to_logical_strokes_not_packed_bytes() {
    let strokes: Vec<_> = (0..=BROWSER_VMA_STROKES)
        .map(|i| stroke(2 * i as i64, 0, 0, 1))
        .collect();
    let bytes = encode_strokes(&strokes[..BROWSER_VMA_STROKES]);
    assert_eq!(bytes.len(), 8203);
    validate_mint_vma(&bytes, BROWSER_VMA_BYTES, BROWSER_VMA_STROKES).unwrap();
    let over = encode_strokes(&strokes);
    assert_eq!(
        validate_mint_vma(&over, BROWSER_VMA_BYTES, BROWSER_VMA_STROKES),
        Err("too many strokes")
    );
}

#[test]
fn compression_does_not_reduce_the_dot_work_budget() {
    let picture = |directions: i64, spacing: i64| {
        let mut s: Vec<_> = (0..directions)
            .map(|i| stroke(i * 5, 3, 2, i * 2 + 1))
            .collect();
        s.extend((0..128).map(|i| stroke(500 + spacing * i, 0, 0, 0)));
        encode_strokes(&s)
    };
    let small = picture(4, 2);
    assert!(small.len() < 4 * 128);
    validate_mint_vma(&small, 8192, 256).unwrap();
    assert_eq!(
        validate_mint_vma(&picture(5, 2), 8192, 256),
        Err("mint VMA dot work exceeds limit")
    );
    validate_mint_vma(&picture(5, 30000), 8192, 256).unwrap();
}

#[test]
fn malformed_packed_records_and_false_flags_are_rejected() {
    assert_eq!(MAGIC, b"VMA\x01");
    assert!(decode_vma(b"VMA\xe0", 1).is_err());
    assert!(decode_vma(b"VMA\x01\0\0\0\0", 1).is_err());
    assert!(decode_vma(b"VMA\x02\xe0", 1).is_err());
    for tail in [
        &[254, 13, 0][..],                       // truncated short vector
        &[254, 13, 0, 96],                       // unused axis
        &[254, 5, 0, 0],                         // false separation flag
        &[254, 15, 0, 0],                        // claimed a missing dot
        &[254, 13, 0, 0, 224],                   // undeclared dot
        &[254, 8, 0, 0, 129, 161],               // nonzero padding
        &[254, 8, 0, 0, 161, 80],                // nonminimal width
        &[254, 8, 0, 0, 63, 0],                  // impossible field size
        &[254, 255, 255, 255, 255, 15, 0, 0, 0], // enormous count, zero-width fields
        &[254, 13, 0, 0, 254, 13, 0, 0],         // second vector prefix
        &[192, 0],                               // predictor has a shorter encoding
        &[255, 1, 2, 0],                         // nonminimal skipped row
        &[255, 128, 0, 0],                       // nonminimal integer
        &[255, 255, 255, 255, 255, 16],          // overflowing integer
        &[1],                                    // no row to continue
    ] {
        let bytes = [MAGIC, tail].concat();
        assert!(decode_vma(&bytes, usize::MAX).is_err(), "{tail:?}");
    }
}
