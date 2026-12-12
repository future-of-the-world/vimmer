pub type Point = [i64; 2];
pub const MAGIC: &[u8] = b"VMA\x01";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stroke {
    pub start: Point,
    pub delta: Point,
}

impl Stroke {
    pub fn end(self) -> Point {
        std::array::from_fn(|i| self.start[i] + self.delta[i])
    }

    pub fn is_dot(self) -> bool {
        self.delta == [0, 0]
    }
}

fn get(bytes: &mut &[u8]) -> Result<u64, &'static str> {
    let mut n = 0;
    for shift in (0..=63).step_by(7) {
        let (&b, rest) = bytes.split_first().ok_or("truncated record")?;
        *bytes = rest;
        if shift == 63 && b > 1 {
            return Err("varint overflow");
        }
        n |= u64::from(b & 127) << shift;
        if b < 128 {
            return if shift > 0 && b == 0 {
                Err("nonminimal varint")
            } else {
                Ok(n)
            };
        }
    }
    Err("varint overflow")
}

fn get_signed(bytes: &mut &[u8]) -> Result<i64, &'static str> {
    let u = get(bytes)?;
    Ok((u >> 1) as i64 ^ -((u & 1) as i64))
}

pub fn decode_vma(bytes: &[u8], limit: usize) -> Result<Vec<Stroke>, &'static str> {
    let mut bytes = bytes.strip_prefix(MAGIC).ok_or("not VMA version 1")?;
    let mut prev = [0i64; 2];
    let mut out = Vec::new();
    while !bytes.is_empty() {
        if out.len() == limit {
            return Err("too many strokes");
        }
        for x in &mut prev {
            *x = add_coordinate(*x, get_signed(&mut bytes)?)?;
        }
        let delta = [get_signed(&mut bytes)?, get_signed(&mut bytes)?];
        for (x, d) in prev.into_iter().zip(delta) {
            add_coordinate(x, d)?;
        }
        out.push(Stroke { start: prev, delta });
    }
    Ok(out)
}

// Only untagged IndexedDB drafts can predate the change to independent
// deltas under the same header. Never use this fallback for files or mints.
#[cfg(any(test, feature = "preview-wasm"))]
pub(crate) fn restore_draft(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    use crate::{BROWSER_VMA_BYTES, BROWSER_VMA_STROKES, encode_strokes, validate_mint_vma};
    let validate = |data: &[u8]| validate_mint_vma(data, BROWSER_VMA_BYTES, BROWSER_VMA_STROKES);
    if bytes.len() > BROWSER_VMA_BYTES {
        return Err("draft too large");
    }
    if validate(bytes).is_ok() {
        return Ok(bytes.to_vec());
    }
    let mut input = bytes.strip_prefix(MAGIC).ok_or("not a VMA draft")?;
    let mut start = [0; 2];
    let mut strokes = Vec::new();
    let mut previous = None;
    while !input.is_empty() {
        if strokes.len() == BROWSER_VMA_STROKES {
            return Err("too many strokes");
        }
        for x in &mut start {
            *x = add_coordinate(*x, get_signed(&mut input)?)?;
        }
        // Old records ended in 0 for dots or 1 + 4*(length-1) + axis.
        let op = get(&mut input)?;
        let axis = (op.saturating_sub(1) % 4) as usize;
        let length = op.div_ceil(4) as i64;
        if previous.is_some_and(|key| key >= (start, axis)) {
            return Err("unordered draft");
        }
        previous = Some((start, axis));
        let unit: Point = [[1, 0], [0, 1], [1, 1], [1, -1]][axis];
        strokes.push(Stroke {
            start,
            delta: unit.map(|n| n * length),
        });
    }
    // Preserve geometry but use current ordering. Reject unanchored, merged,
    // redundant or out-of-range data rather than guessing at damaged drawings.
    strokes.sort_unstable();
    let converted = encode_strokes(&strokes);
    validate(&converted)?;
    Ok(converted)
}

#[test]
fn restores_only_canonical_local_drafts() {
    let old = b"VMA\x01\0\0\x06";
    let current = b"VMA\x01\0\0\0\x04";
    assert!(decode_vma(old, 1).is_err());
    assert_eq!(restore_draft(old).unwrap(), current);
    assert_eq!(restore_draft(current).unwrap(), current);
    // Horizontal precedes vertical in the old layout, not the new one.
    assert_eq!(
        restore_draft(b"VMA\x01\0\0\x05\0\0\x06").unwrap(),
        crate::compile_vms("kjl").unwrap()
    );
    for bytes in [
        b"VMA\x01\0\0\x80".as_slice(),
        b"VMA\x01\x02\0\x06",
        b"VMA\x01\0\0\x06\0\0\x05",
    ] {
        assert!(restore_draft(bytes).is_err());
    }
}

fn add_coordinate(x: i64, delta: i64) -> Result<i64, &'static str> {
    x.checked_add(delta)
        .and_then(|n| i32::try_from(n).ok())
        .map(i64::from)
        .ok_or("coordinate outside VMA range")
}
