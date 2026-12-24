//! Permanent drawing identity. A decoder supplies geometry, never bytes to hash.
use crate::{BROWSER_VMA_BYTES, BROWSER_VMA_STROKES, Stroke, normalize_strokes, picture};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

/// For independent clients starting with arbitrary strokes, including retraces.
pub fn geometry_id(strokes: &[Stroke]) -> Result<[u8; 32], &'static str> {
    let strokes = normalize_strokes(strokes)?;
    if strokes.is_empty() {
        return Err("empty scratch");
    }
    Ok(fold(strokes))
}

/// Authenticate stored artwork only after verifying its canonical encoding.
/// Normalizing untrusted bytes alone would also accept noncanonical submissions.
pub fn drawing_id(bytes: &[u8]) -> Result<[u8; 32], &'static str> {
    let (strokes, _) = picture::validated_drawing(bytes, BROWSER_VMA_BYTES, BROWSER_VMA_STROKES)?;
    Ok(fold(strokes))
}

fn fold(mut strokes: Vec<Stroke>) -> [u8; 32] {
    // Do not inherit a particular encoder's traversal or paint order. Signed
    // dy breaks ties for vectors; canonical spans never share a row start.
    strokes.sort_unstable_by_key(|s| {
        let [x, y] = s.start;
        let [dx, dy] = s.delta;
        if dy == 0 {
            (true, y, x, 0, 0)
        } else {
            (false, x, y, dx, dy)
        }
    });

    static SEED: LazyLock<[u8; 32]> = LazyLock::new(|| Sha256::digest(b"unique").into());
    let mut state = *SEED;
    for chunk in strokes.chunks(6) {
        // SHA256(state || six 124-bit slots || u8 actual count). Pack four
        // unsigned 31-bit endpoints MSB first, without aligning each record.
        // Zero slots pad only a short final block. No extra terminal block.
        let mut block = [0u8; 126];
        block[..32].copy_from_slice(&state);
        let mut offset = 32;
        let mut pending = 0u64;
        let mut bits = 0;
        for stroke in chunk {
            for coord in stroke.start.into_iter().chain(stroke.end()) {
                debug_assert!((0..=i64::from(i32::MAX)).contains(&coord));
                pending = (pending << 31) | coord as u64;
                bits += 31;
                while bits >= 8 {
                    bits -= 8;
                    block[offset] = (pending >> bits) as u8;
                    offset += 1;
                }
            }
        }
        if bits != 0 {
            block[offset] = (pending << (8 - bits)) as u8;
        }
        block[125] = chunk.len() as u8;
        state = Sha256::digest(block).into();
    }
    state
}
