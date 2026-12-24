use vimmer_script::{Stroke, drawing_id, encode_strokes, geometry_id};

fn line([x, y, u, v]: [i64; 4]) -> Stroke {
    Stroke {
        start: [x, y],
        delta: [u - x, v - y],
    }
}

fn check(records: &[[i64; 4]], expected: &str) {
    let strokes: Vec<_> = records.iter().copied().map(line).collect();
    let id = geometry_id(&strokes).unwrap();
    assert_eq!(id.map(|b| format!("{b:02x}")).concat(), expected);
    let canonical = vimmer_script::normalize_strokes(&strokes).unwrap();
    assert_eq!(drawing_id(&encode_strokes(&canonical)).unwrap(), id);
}

#[test]
fn permanent_geometry_vectors() {
    check(
        &[[0; 4]],
        "b1514998da2f2cc03a07d778c48309d6aa09a44b3ffcef24f9b26e2ba505d77f",
    );
    check(
        &[[0, 0, 1, 0], [0, 0, 0, 1]],
        "3c3c8793f3fc3014168644412968309d507c280d80b9979ca55e525d826f622d",
    );
    let dots: Vec<_> = (0..7).map(|i| [i * 2, 0, i * 2, 0]).collect();
    check(
        &dots[..6],
        "84fe1716cb15b1096a970f8cdb47a79f94bef09a9a13f8321ab8dca265547b93",
    );
    check(
        &dots,
        "1a9f48dea619401f3ef1f63f05472f0e952f7c94a5832af1dd34e3ac2126916d",
    );
    check(
        &[[0, 3, 0, 3], [0, 1, 1, 2], [0, 1, 1, 0], [2, 0, 3, 0]],
        "b8f116c6ca5b97fc0e71af54a1e3eba8d5007b16871cbb6724252fe7c9b5b957",
    );
    check(
        &[[0, 2147483647, 2147483647, 0]],
        "130875c0b3935895cf1e8fc7503842d884085f065ed62d3c3d9e7dad45848b79",
    );
}

#[test]
fn translation_and_retracing_preserve_identity_but_other_transforms_do_not() {
    let original = [[0, 0, 6, 3], [2, 5, 2, 5]].map(line);
    let redrawn = [
        [1, 0, -3, -2],
        [1, 0, 3, 1],
        [3, 1, -1, -1],
        [-1, -1, -1, -1],
        [-1, 3, -1, 3],
        [-1, 3, -1, 3],
    ]
    .map(line);
    let id = geometry_id(&original).unwrap();
    assert_eq!(id, geometry_id(&redrawn).unwrap());
    assert!(drawing_id(&encode_strokes(&redrawn)).is_err());
    for changed in [
        [[0, 0, 6, 3], [2, 4, 2, 4]],
        [[0, 0, 12, 6], [4, 10, 4, 10]],
        [[0, 0, -6, 3], [-2, 5, -2, 5]],
        [[0, 0, -3, 6], [-5, 2, -5, 2]],
    ] {
        assert_ne!(id, geometry_id(&changed.map(line)).unwrap());
    }
    assert!(geometry_id(&[]).is_err());
    assert!(drawing_id(b"VMA\x01").is_err());
    assert!(drawing_id(b"VMA\x02\xe0").is_err());
}
