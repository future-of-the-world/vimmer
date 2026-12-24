pub type Point = [i64; 2];
// Pre-mainnet format changes replace version 1 rather than adding decoders.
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

// A file has an optional packed sequence of non-horizontal vectors, then
// horizontal spans (including dots) in scanline order. Only the first
// instruction can introduce vectors or literal, unnormalised geometry.
const VECTORS: u8 = 254;
const LITERALS: u8 = 0; // A gap cannot precede the first scanline.
const SKIP: u8 = 255;
const MAX: i64 = i32::MAX as i64;
const INVALID: &str = "invalid VMA record";
const LIMIT: &str = "too many strokes";
const RANGE: &str = "coordinate outside VMA range";
type Result<T> = std::result::Result<T, &'static str>;

fn put(out: &mut Vec<u8>, mut value: i64) {
    while value >= 128 {
        out.push(value as u8 | 128);
        value >>= 7;
    }
    out.push(value as u8);
}
fn byte(bytes: &mut &[u8]) -> Result<u8> {
    let (&v, rest) = bytes.split_first().ok_or("truncated record")?;
    *bytes = rest;
    Ok(v)
}
fn get(bytes: &mut &[u8]) -> Result<i64> {
    let mut value = 0;
    for shift in (0..=28).step_by(7) {
        let v = byte(bytes)?;
        if shift == 28 && v > 15 {
            return Err("varint overflow");
        }
        value |= i64::from(v & 127) << shift;
        if v < 128 {
            if shift != 0 && v == 0 {
                return Err("nonminimal varint");
            }
            return Ok(value);
        }
    }
    Err("varint overflow")
}
fn zigzag(n: i64) -> i64 {
    (n << 1) ^ (n >> 63)
}
fn signed(n: i64) -> i64 {
    (n >> 1) ^ -(n & 1)
}

// Arbitrary stroke lists are also used by the desktop tools before
// normalisation. Preserve order, signed endpoints and reversed strokes.
// These literals are never emitted for a canonical picture.
fn literals(strokes: &[Stroke]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.push(LITERALS);
    for s in strokes {
        for (start, delta) in s.start.into_iter().zip(s.delta) {
            for value in [start, start.saturating_add(delta)] {
                // An out-of-range input must not wrap into a valid coordinate.
                put(
                    &mut out,
                    if i32::try_from(value).is_ok() {
                        zigzag(value)
                    } else {
                        1 << 32
                    },
                );
            }
        }
    }
    out
}
fn read_literals(mut bytes: &[u8], limit: usize) -> Result<Vec<Stroke>> {
    if bytes.is_empty() {
        return Err(INVALID);
    }
    let mut out = Vec::new();
    while !bytes.is_empty() {
        if out.len() == limit {
            return Err(LIMIT);
        }
        let mut start = [0; 2];
        let mut delta = [0; 2];
        for i in 0..2 {
            start[i] = signed(get(&mut bytes)?);
            delta[i] = signed(get(&mut bytes)?) - start[i];
        }
        out.push(Stroke { start, delta });
    }
    Ok(out)
}

pub fn encode_strokes(strokes: &[Stroke]) -> Vec<u8> {
    if strokes.windows(2).any(|p| p[0] >= p[1])
        || strokes.iter().any(|s| {
            s.delta < [0, 0]
                || s.start
                    .into_iter()
                    .zip(s.delta)
                    .any(|(x, d)| !(0..=MAX).contains(&x) || !(-x..=MAX - x).contains(&d))
        })
    {
        return literals(strokes);
    }
    let (mut rows, vectors): (Vec<_>, Vec<_>) =
        strokes.iter().copied().partition(|s| s.delta[1] == 0);
    rows.sort_unstable_by_key(|s| (s.start[1], s.start[0]));
    let mut out = MAGIC.to_vec();
    if !vectors.is_empty() {
        write_vectors(&mut out, &vectors, rows.iter().any(|s| s.is_dot()));
    }
    let mut row = -1;
    let mut end = 0;
    let mut first = [0, 0];
    for s in rows {
        let [x, y] = s.start;
        let len = s.delta[0];
        if y == row {
            let gap = x - end;
            if gap <= 0 {
                return literals(strokes);
            }
            // Two nibbles, with an escape at 11 for the gap and 15 for length.
            out.push((((gap - 1).min(11) << 4) | len.min(15)) as u8);
            if gap >= 12 {
                put(&mut out, gap - 12)
            }
            if len >= 15 {
                put(&mut out, len - 15)
            }
        } else {
            if y == row + 1 {
                let dx = zigzag(x - first[0]);
                let dl = zigzag(len - first[1]);
                if dx < 5 && dl < 6 {
                    out.push((224 + dx * 6 + dl) as u8)
                } else {
                    out.push(192 + dx.min(31) as u8);
                    if dx >= 31 {
                        put(&mut out, dx - 31)
                    }
                    put(&mut out, dl);
                }
            } else {
                out.push(SKIP);
                let skip = (y - row - 2) * 2;
                if x < 16 && len < 16 {
                    put(&mut out, skip);
                    out.push((x * 16 + len) as u8)
                } else {
                    put(&mut out, skip + 1);
                    put(&mut out, x);
                    put(&mut out, len)
                }
            }
            first = [x, len];
            row = y;
        }
        end = x + len;
    }
    out
}

fn read_row(tag: u8, bytes: &mut &[u8], row: &mut i64, first: [i64; 2]) -> Result<[i64; 2]> {
    *row += 1;
    if tag == SKIP {
        let skip = get(bytes)?;
        *row += 1 + (skip >> 1);
        if skip & 1 == 0 {
            let packed = byte(bytes)?;
            return Ok([i64::from(packed >> 4), i64::from(packed & 15)]);
        }
        let pair = [get(bytes)?, get(bytes)?];
        return if pair[0] < 16 && pair[1] < 16 {
            Err(INVALID)
        } else {
            Ok(pair)
        };
    }
    let (dx, dl) = if tag >= 224 {
        let packed = i64::from(tag - 224);
        (packed / 6, packed % 6)
    } else {
        let dx = if tag == 223 {
            31 + get(bytes)?
        } else {
            i64::from(tag - 192)
        };
        let dl = get(bytes)?;
        if dx < 5 && dl < 6 {
            return Err(INVALID);
        }
        (dx, dl)
    };
    Ok([first[0] + signed(dx), first[1] + signed(dl)])
}

const AXES: i64 = 1;
const DOTS: i64 = 2;
const SHORT: i64 = 4;
const SEPARATE: i64 = 8;
const SHORT_WIDTHS: [u32; 4] = [4, 5, 2, 5];
fn axis([u, v]: Point) -> Option<u32> {
    if u == 0 {
        Some(0)
    } else if u == v {
        Some(1)
    } else if u == -v {
        Some(2)
    } else {
        None
    }
}
fn separated(a: Stroke, b: Stroke) -> bool {
    a.start[0] < b.start[0] && a.end()[0] <= b.start[0]
}
fn short(count: usize, axes: bool, [x, y, _, v]: [u32; 4]) -> bool {
    axes && count <= 3 && x <= 4 && y <= 5 && v <= 5
}

fn write_vectors(out: &mut Vec<u8>, vectors: &[Stroke], dots: bool) {
    let axes = vectors.iter().all(|s| axis(s.delta).is_some());
    let fields = || {
        let mut prev = 0;
        vectors.iter().map(move |s| {
            let [x, y] = s.start;
            let [u, v] = s.delta;
            let step = (x - prev) as u32;
            prev = x;
            if axes {
                [step, y as u32, axis(s.delta).unwrap(), (v.abs() - 1) as u32]
            } else {
                [step, y as u32, u as u32, (zigzag(v) - 1) as u32]
            }
        })
    };
    let mut union = [0u32; 4];
    for raw in fields() {
        for i in 0..4 {
            union[i] |= raw[i];
        }
    }
    let mut widths = union.map(|v| 32 - v.leading_zeros());
    let mut header = ((vectors.len() as i64 - 1) << 4) | if axes { AXES } else { 0 };
    if dots {
        header |= DOTS
    }
    if short(vectors.len(), axes, widths) {
        header |= SHORT
    }
    if vectors.windows(2).all(|p| separated(p[0], p[1])) {
        header |= SEPARATE
    }
    out.push(VECTORS);
    put(out, header);
    if header & SHORT != 0 {
        widths = SHORT_WIDTHS
    } else {
        let [x, y, u, v] = widths;
        let packed = (x << 16) | (y << 11) | (u << 6) | v;
        out.extend_from_slice(&packed.to_be_bytes()[1..]);
    }
    // MSB first. Each step appends at most 32 bits to at most 7 pending bits.
    let (mut buf, mut bits) = (0u64, 0);
    for raw in fields() {
        for (value, width) in raw.into_iter().zip(widths) {
            buf = (buf << width) | u64::from(value);
            bits += width;
            while bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8)
            }
        }
    }
    if bits != 0 {
        out.push((buf << (8 - bits)) as u8)
    }
}

fn vector_header(bytes: &mut &[u8], limit: usize) -> Result<(i64, usize, [u32; 4])> {
    let header = get(bytes)?;
    let count = (header >> 4) as usize + 1;
    if count > limit {
        return Err(LIMIT);
    }
    let widths = if header & SHORT != 0 {
        SHORT_WIDTHS
    } else {
        let packed = u32::from_be_bytes([0, byte(bytes)?, byte(bytes)?, byte(bytes)?]);
        if packed >> 16 > 31 || packed & 63 > 32 {
            return Err(INVALID);
        }
        [
            packed >> 16,
            (packed >> 11) & 31,
            (packed >> 6) & 31,
            packed & 63,
        ]
    };
    Ok((header, count, widths))
}

// Only called on validated drawings. Expose framing, not a second parser.
#[cfg(feature = "preview-wasm")]
pub(crate) fn vector_layout(bytes: &[u8]) -> Result<([u32; 4], usize)> {
    let mut body = &bytes[MAGIC.len()..];
    if body.first() != Some(&VECTORS) {
        return Ok(([0; 4], body.len()));
    }
    body = &body[1..];
    let (_, count, widths) = vector_header(&mut body, usize::MAX)?;
    let bits = count * widths.iter().sum::<u32>() as usize;
    Ok((widths, body.len() - bits.div_ceil(8)))
}

fn read_vectors(bytes: &mut &[u8], limit: usize, out: &mut Vec<Stroke>) -> Result<bool> {
    let (header, count, widths) = vector_header(bytes, limit)?;
    let axes = header & AXES != 0;
    let compact = header & SHORT != 0;
    let stride = widths.iter().sum::<u32>() as usize;
    if stride == 0 || count > bytes.len().saturating_mul(8) / stride {
        return Err(INVALID);
    }
    let mut union = [0u32; 4];
    let (mut buf, mut bits) = (0u64, 0);
    let mut x = 0;
    let mut separate = true;
    let mut all_axes = true;
    for _ in 0..count {
        let mut raw = [0; 4];
        for (i, width) in widths.into_iter().enumerate() {
            while bits < width {
                buf = (buf << 8) | u64::from(byte(bytes)?);
                bits += 8;
            }
            bits -= width;
            raw[i] = ((buf >> bits) & ((1u64 << width) - 1)) as i64;
            union[i] |= raw[i] as u32;
        }
        let [step, y, u, v] = raw;
        x += step;
        let n = v + 1;
        let [dx, dy] = if axes {
            match u {
                0 => [0, n],
                1 => [n, n],
                2 => [n, -n],
                _ => return Err(INVALID),
            }
        } else {
            [u, signed(n)]
        };
        if x + dx > MAX || !(0..=MAX).contains(&(y + dy)) || dx == 0 && dy <= 0 {
            return Err(RANGE);
        }
        let stroke = Stroke {
            start: [x, y],
            delta: [dx, dy],
        };
        if let Some(&prev) = out.last() {
            if stroke <= prev {
                return Err(INVALID);
            }
            separate &= separated(prev, stroke);
        }
        all_axes &= axis(stroke.delta).is_some();
        out.push(stroke);
    }
    let required = union.map(|v| 32 - v.leading_zeros());
    if compact != short(count, axes, required)
        || !compact && widths != required
        || buf & ((1u64 << bits) - 1) != 0
        || axes != all_axes
        || separate != (header & SEPARATE != 0)
    {
        return Err(INVALID);
    }
    Ok(header & DOTS != 0)
}

pub fn decode_vma(bytes: &[u8], limit: usize) -> Result<Vec<Stroke>> {
    let mut bytes = bytes.strip_prefix(MAGIC).ok_or("not VMA version 1")?;
    if let Some((&LITERALS, rest)) = bytes.split_first() {
        return read_literals(rest, limit);
    }
    let mut out = Vec::with_capacity((bytes.len() / 2 + 8).min(limit));
    let expected = if let Some((&VECTORS, rest)) = bytes.split_first() {
        bytes = rest;
        Some(read_vectors(&mut bytes, limit, &mut out)?)
    } else {
        None
    };
    let vectors = out.len();
    let mut dots = false;
    let (mut row, mut end, mut width) = (-1, 0, 0);
    let mut first = [0, 0];
    while let Some((&tag, rest)) = bytes.split_first() {
        if out.len() == limit {
            return Err(LIMIT);
        }
        bytes = rest;
        let [x, len] = match tag {
            VECTORS => return Err(INVALID),
            0..=191 => {
                if row < 0 {
                    return Err(INVALID);
                }
                let gap = if tag >= 176 {
                    12 + get(&mut bytes)?
                } else {
                    i64::from(tag >> 4) + 1
                };
                let len = if tag & 15 == 15 {
                    15 + get(&mut bytes)?
                } else {
                    i64::from(tag & 15)
                };
                [end + gap, len]
            }
            _ => {
                first = read_row(tag, &mut bytes, &mut row, first)?;
                first
            }
        };
        end = x + len;
        if x < 0 || len < 0 || end > MAX || row > MAX {
            return Err(RANGE);
        }
        width = width.max(x);
        dots |= len == 0;
        out.push(Stroke {
            start: [x, row],
            delta: [len, 0],
        });
    }
    if expected.is_some_and(|flag| flag != dots) {
        return Err(INVALID);
    }
    // Restore the canonical paint order: overlapping antialiased strokes
    // must blend in exactly the same order as the compiler's geometry.
    if vectors == out.len() || out.is_sorted() {
        return Ok(out);
    }
    if vectors == 0 && width < 8192 && out.len() > 128 {
        // Stable counting sort: spans with equal x are already sorted by y.
        let mut positions = vec![0usize; width as usize + 2];
        for s in &out {
            positions[s.start[0] as usize + 1] += 1;
        }
        for i in 1..positions.len() {
            positions[i] += positions[i - 1];
        }
        let mut sorted = vec![out[0]; out.len()];
        for s in out {
            let index = &mut positions[s.start[0] as usize];
            sorted[*index] = s;
            *index += 1;
        }
        return Ok(sorted);
    }
    if vectors > 0 && out.len() > 128 {
        let (prefix, rows) = out.split_at_mut(vectors);
        rows.sort_unstable();
        let mut sorted = Vec::with_capacity(prefix.len() + rows.len());
        let mut rest = &*prefix;
        for &s in rows.iter() {
            let n = rest.partition_point(|v| *v < s);
            sorted.extend_from_slice(&rest[..n]);
            sorted.push(s);
            rest = &rest[n..];
        }
        sorted.extend_from_slice(rest);
        return Ok(sorted);
    }
    out.sort_unstable();
    Ok(out)
}
