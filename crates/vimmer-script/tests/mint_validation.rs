use vimmer_script::{
    Stroke, canonical_strokes, compile_vms, decode_vma, decompile_vma, encode_strokes,
    validate_mint_vma,
};

#[test]
fn strict_does_not_mean_simply_decodable() {
    let square = compile_vms("glkhjg").unwrap();
    assert_eq!(square, compile_vms("gjhklg").unwrap());
    assert!(validate_mint_vma(&square, square.len(), 4).is_ok());
    assert!(validate_mint_vma(&square, square.len() - 1, 4).is_err());
    assert!(validate_mint_vma(&square, square.len(), 3).is_err());
    let line = stroke([0, 0], [1, 0]);
    let dot = stroke([0, 0], [0, 0]);
    for records in [
        &[][..],
        &[line, line],
        &[stroke([1, 0], [1, 0])],
        &[line, stroke([1, 0], [1, 0])],
        &[dot, line],
        &[line, stroke([1, 0], [0, 0])],
        &[stroke([1, 0], [0, 0]), dot],
    ] {
        let bytes = encode_strokes(records);
        assert_eq!(decode_vma(&bytes, 16).unwrap(), records);
        assert!(validate_mint_vma(&bytes, 127, 16).is_err());
    }
}

fn stroke(start: [i64; 2], delta: [i64; 2]) -> Stroke {
    Stroke { start, delta }
}

#[test]
fn arbitrary_stroke_round_trips_as_geometry_and_vms() {
    // The encoder orients strokes left-to-right after normalization.
    let up_left = stroke([1, 0], [-1, 2]);
    assert_eq!(
        decode_vma(&encode_strokes(&[up_left]), 1).unwrap(),
        [up_left]
    );
    let normalized = [stroke([0, 2], [1, -2])];
    let bytes = b"VMA\x02\xfe\x08\x00\x10\x42\xb0";
    assert_eq!(
        canonical_strokes(&encode_strokes(&[up_left]), 1).unwrap(),
        normalized
    );
    assert_eq!(encode_strokes(&normalized), bytes);
    assert!(validate_mint_vma(bytes, bytes.len(), 1).is_ok());
    let script = decompile_vma(bytes).unwrap();
    assert_eq!(vimmer_script::compile_vms(&script).unwrap(), bytes);
}

#[test]
fn normalizes_arbitrary_collinear_spans_and_only_removes_covered_dots() {
    let bytes = encode_strokes(&[
        stroke([2, 4], [-2, -4]),
        stroke([1, 2], [2, 4]),
        stroke([3, 6], [1, 2]),
        stroke([1, 2], [0, 0]),
        stroke([1, 3], [0, 0]),
        stroke([2, 0], [1, 2]),
        stroke([4, 8], [0, 0]),
    ]);
    assert_eq!(
        canonical_strokes(&bytes, 7).unwrap(),
        [
            stroke([0, 0], [4, 8]),
            stroke([1, 3], [0, 0]),
            stroke([2, 0], [1, 2])
        ]
    );
}

#[test]
fn raw_deltas_can_span_signed_endpoints_but_anchored_extent_is_bounded() {
    let raw = stroke([i32::MIN.into(), 0], [u32::MAX.into(), 1]);
    let bytes = encode_strokes(&[raw]);
    assert_eq!(decode_vma(&bytes, 1).unwrap(), [raw]);
    assert!(canonical_strokes(&bytes, 1).is_err());
    let start = [i32::MAX.into(), 0];
    assert!(decode_vma(&encode_strokes(&[stroke(start, [i64::MAX, 0])]), 1).is_err());
}
