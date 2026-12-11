use vimmer_script::{
    Stroke, canonical_strokes, compile_vms, decode_vma, decompile_vma, encode_strokes,
    validate_mint_vma,
};

#[test]
fn strict_does_not_mean_simply_decodable() {
    let square = compile_vms("glkhjg").unwrap();
    assert_eq!(square, compile_vms("gjhklg").unwrap());
    assert!(validate_mint_vma(&square, 20, 4).is_ok());
    assert!(validate_mint_vma(&square, 19, 4).is_err());
    assert!(validate_mint_vma(&square, 20, 3).is_err());
    for records in [
        &[][..],
        &[0, 0, 2, 0, 0, 0, 2, 0], // duplicate line
        &[2, 0, 2, 0],             // unanchored
        &[0, 0, 2, 0, 2, 0, 2, 0], // touching segments
        &[0, 0, 0, 0, 0, 0, 2, 0], // dot at the start
        &[0, 0, 2, 0, 2, 0, 0, 0], // dot at the end
        &[2, 0, 0, 0, 1, 0, 0, 0], // reversed order
        &[128, 0, 0, 0, 0],        // nonminimal field
    ] {
        let mut bytes = b"VMA\x01".to_vec();
        bytes.extend(records);
        assert!(validate_mint_vma(&bytes, 127, 16).is_err());
    }
}

fn stroke(start: [i64; 2], delta: [i64; 2]) -> Stroke {
    Stroke { start, delta }
}

#[test]
fn arbitrary_stroke_round_trips_as_geometry_but_not_current_vms() {
    // The encoder orients strokes left-to-right after normalization.
    let up_left = stroke([1, 0], [-1, 2]);
    assert_eq!(
        decode_vma(&encode_strokes(&[up_left]), 1).unwrap(),
        [up_left]
    );
    let normalized = [stroke([0, 2], [1, -2])];
    let bytes = b"VMA\x01\0\x04\x02\x03";
    assert_eq!(
        canonical_strokes(&encode_strokes(&[up_left]), 1).unwrap(),
        normalized
    );
    assert_eq!(encode_strokes(&normalized), bytes);
    assert!(validate_mint_vma(bytes, 8, 1).is_ok());
    assert_eq!(
        decompile_vma(bytes),
        Err("off-axis stroke cannot be represented in current Vimmerscript")
    );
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
