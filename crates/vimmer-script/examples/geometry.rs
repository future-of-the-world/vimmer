//! Random stroke geometry for the differential check of the Rust reference
//! against the drawing Validator. `ton/sim/geometry.test.mjs` runs this
//! example and submits every line over an actual Check message, so the
//! Validator's verdict must agree with `validate_mint_vma` on each one.
//!
//! The Vimmerscript fuzz in the sandbox suite only reaches axis-aligned ink.
//! These families also exercise off-axis slopes, shared starts, the column and
//! baseline index modes, the row lookahead, touching collinear pieces,
//! covered dots, unanchored copies, perturbed vector prefixes and byte
//! mutations. A disagreement is reported together with the exact bytes.
//!
//! Each line is `<verdict><TAB><family><TAB><hex>`, where the verdict is `ok`
//! when `validate_mint_vma` accepts the bytes and the error otherwise.
//!
//! ```text
//! cargo run --release -p vimmer-script --example geometry -- SEED CASES
//! ```

use std::io::Write;
use vimmer_script::{
    MAGIC, Stroke, decode_vma, encode_strokes, normalize_strokes, validate_mint_vma,
};

const MAX_BYTES: usize = 256 * 1024;
const MAX_STROKES: usize = 32_768;
const VECTORS: u8 = 254;
const SHORT_WIDTHS: [u32; 4] = [4, 5, 2, 5];
const AXES: u8 = 1;
const DOTS: u8 = 2;
const SHORT: u8 = 4;
const SEPARATE: u8 = 8;
/// Rejecting a mutated large file costs the Validator many checkpoint rounds.
const MUTATION_LIMIT: usize = 4096;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: i64) -> i64 {
        (self.next() % n as u64) as i64
    }
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + self.below(hi - lo + 1)
    }
    fn chance(&mut self, percent: i64) -> bool {
        self.below(100) < percent
    }
}

fn stroke(x: i64, y: i64, u: i64, v: i64) -> Stroke {
    Stroke {
        start: [x, y],
        delta: [u, v],
    }
}

// Mostly small integer slopes with either sign; a third is axis-aligned.
fn direction(r: &mut Rng) -> (i64, i64) {
    match r.below(10) {
        0..=2 => (0, 1),
        3..=4 => (1, 1),
        5..=6 => (1, -1),
        _ => {
            let dx = r.range(1, 8);
            let mut dy = 0;
            while dy == 0 {
                dy = r.range(-8, 8);
            }
            (dx, dy)
        }
    }
}

// Small components in either mode keep a fan of vectors narrow enough to index.
fn fan_direction(r: &mut Rng) -> (i64, i64) {
    match r.below(6) {
        0 => (0, 1),
        1 => (1, 1),
        2 => (1, -1),
        3 => (r.range(1, 4), r.range(1, 4)),
        4 => (r.range(1, 4), -r.range(1, 4)),
        _ => (1, r.range(2, 9)),
    }
}

fn verdict(bytes: &[u8]) -> String {
    match validate_mint_vma(bytes, MAX_BYTES, MAX_STROKES) {
        Ok(()) => "ok".to_string(),
        Err(e) => format!("err:{e}"),
    }
}

fn line(out: &mut Vec<u8>, family: &str, bytes: &[u8]) {
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    writeln!(out, "{}\t{family}\t{hex}", verdict(bytes)).unwrap();
}

// Sorted, left-to-right strokes that the encoder keeps in the compact form.
fn compact(strokes: &[Stroke]) -> Option<Vec<u8>> {
    let mut sorted = strokes.to_vec();
    sorted.sort_unstable();
    if sorted.windows(2).any(|p| p[0] >= p[1]) || sorted.iter().any(|s| s.delta < [0, 0]) {
        return None;
    }
    let bytes = encode_strokes(&sorted);
    (bytes.get(MAGIC.len()).is_none_or(|&b| b != 0)).then_some(bytes)
}

// Encodes arbitrary strokes as a desktop tool would, leaving only the
// Validator's own canonical rules to reject the result.
fn raw(out: &mut Vec<u8>, family: &str, strokes: &[Stroke]) {
    if let Some(bytes) = compact(strokes) {
        line(out, family, &bytes);
    }
}

fn emit(out: &mut Vec<u8>, family: &str, strokes: &[Stroke], r: &mut Rng, variants: bool) {
    let Ok(canon) = normalize_strokes(strokes) else {
        return;
    };
    let Some(bytes) = compact(&canon) else {
        return;
    };
    line(out, family, &bytes);
    if !variants {
        return;
    }
    perturb(out, family, &bytes);
    // Unanchored copies of the canonical strokes: translated by (3, 2), or by
    // one cell along X only.
    for (name, [dx, dy]) in [("shifted", [3, 2]), ("shiftedx", [1, 0])] {
        let moved: Vec<Stroke> = canon
            .iter()
            .map(|s| Stroke {
                start: [s.start[0] + dx, s.start[1] + dy],
                delta: s.delta,
            })
            .collect();
        raw(out, name, &moved);
    }
    // Unnormalized input: a collinear piece split off the first long stroke.
    let mut pieces = strokes.to_vec();
    if let Some(s) = strokes
        .iter()
        .find(|s| s.delta[0] > 1 || s.delta[1].abs() > 1)
    {
        let half = [s.delta[0] / 2, s.delta[1] / 2];
        pieces.push(Stroke {
            start: [s.start[0] + half[0], s.start[1] + half[1]],
            delta: [s.delta[0] - half[0], s.delta[1] - half[1]],
        });
    }
    raw(out, "unnormalized", &pieces);
    mutate(out, family, &bytes, r);
}

fn mutate(out: &mut Vec<u8>, family: &str, bytes: &[u8], r: &mut Rng) {
    if bytes.len() > MUTATION_LIMIT || bytes.len() < 4 {
        return;
    }
    let last = bytes.len() as i64 - 1;
    for variant in 0..4 {
        let mut m = bytes.to_vec();
        match variant {
            0 => {
                let at = r.range(3, last) as usize;
                m[at] ^= 1 << r.below(8);
            }
            1 => m.truncate(r.range(3, last) as usize),
            2 => m.push(0x80),
            _ => {
                let n = r.range(1, bytes.len() as i64 - 2) as usize;
                let tail = bytes[bytes.len() - n..].to_vec();
                m.extend_from_slice(&tail);
            }
        }
        line(out, &format!("mut{variant}:{family}"), &m);
    }
}

fn axis_code([u, v]: [i64; 2]) -> Option<u32> {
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

fn zigzag(n: i64) -> i64 {
    (n << 1) ^ (n >> 63)
}

// The four packed fields of one vector in either mode.
fn fields(s: Stroke, step: i64, axes: bool) -> [u32; 4] {
    let [_, y] = s.start;
    let [u, v] = s.delta;
    if axes {
        [
            step as u32,
            y as u32,
            axis_code(s.delta).unwrap_or(0),
            (v.abs() - 1) as u32,
        ]
    } else {
        [step as u32, y as u32, u as u32, (zigzag(v) - 1) as u32]
    }
}

fn widths(vectors: &[Stroke], axes: bool) -> [u32; 4] {
    let mut union = [0u32; 4];
    let mut prev = 0;
    for &s in vectors {
        for (i, value) in fields(s, s.start[0] - prev, axes).into_iter().enumerate() {
            union[i] |= value;
        }
        prev = s.start[0];
    }
    union.map(|v| 32 - v.leading_zeros())
}

struct Prefix {
    vectors: Vec<Stroke>,
    strokes: Vec<Stroke>,
    /// Offset of the row instructions behind the vector bitstream.
    rows_at: usize,
    short: bool,
    dots: u8,
}

/// Splits a canonical file into its parts. `decode_vma` restores paint order,
/// so vectors are selected by shape rather than by position.
fn prefix(bytes: &[u8]) -> Option<Prefix> {
    if bytes.get(MAGIC.len()) != Some(&VECTORS) {
        return None;
    }
    let strokes: Vec<Stroke> = decode_vma(bytes, usize::MAX).ok()?;
    let vectors: Vec<Stroke> = strokes
        .iter()
        .copied()
        .filter(|s| s.delta[1] != 0)
        .collect();
    let (mut at, mut header, mut shift) = (MAGIC.len() + 1, 0i64, 0);
    loop {
        let b = bytes[at];
        at += 1;
        header |= i64::from(b & 127) << shift;
        shift += 7;
        if b < 128 {
            break;
        }
    }
    let short = header & i64::from(SHORT) != 0;
    let widths = if short {
        SHORT_WIDTHS
    } else {
        let packed = (u32::from(bytes[at]) << 16)
            | (u32::from(bytes[at + 1]) << 8)
            | u32::from(bytes[at + 2]);
        at += 3;
        [
            packed >> 16,
            (packed >> 11) & 31,
            (packed >> 6) & 31,
            packed & 63,
        ]
    };
    at += (widths.iter().sum::<u32>() * vectors.len() as u32).div_ceil(8) as usize;
    Some(Prefix {
        vectors,
        strokes,
        rows_at: at,
        short,
        dots: if header & i64::from(DOTS) != 0 {
            DOTS
        } else {
            0
        },
    })
}

// Mirrors the encoder's vector prefix with caller-chosen widths and flags.
fn encode_prefix(vectors: &[Stroke], widths: [u32; 4], flags: u8, pad: u8) -> Vec<u8> {
    let axes = flags & AXES != 0;
    let mut out = vec![VECTORS];
    let mut h = ((vectors.len() as i64 - 1) << 4) | i64::from(flags);
    loop {
        let b = (h & 127) as u8;
        h >>= 7;
        if h == 0 {
            out.push(b);
            break;
        }
        out.push(b | 128);
    }
    if flags & SHORT == 0 {
        let [x, y, u, v] = widths;
        out.extend_from_slice(&((x << 16) | (y << 11) | (u << 6) | v).to_be_bytes()[1..]);
    }
    let (mut buf, mut bits) = (0u64, 0u32);
    let mut prev = 0;
    for &s in vectors {
        for (value, width) in fields(s, s.start[0] - prev, axes).into_iter().zip(widths) {
            if width > 0 {
                buf = (buf << width) | (u64::from(value) & ((1u64 << width) - 1));
            }
            bits += width;
            while bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
            }
        }
        prev = s.start[0];
    }
    if bits != 0 {
        out.push(((buf << (8 - bits)) as u8) | (pad & ((1u8 << (8 - bits)) - 1)));
    }
    out
}

// Re-encodes the vector prefix with widths and flags the canonical encoder
// never chooses, or re-adds ink that normalization removes. The Rust
// reference rejects each file; the Validator must reject it as malformed too.
fn perturb(out: &mut Vec<u8>, family: &str, bytes: &[u8]) {
    let Some(Prefix {
        vectors,
        strokes,
        rows_at,
        short,
        dots,
    }) = prefix(bytes)
    else {
        return;
    };
    let rows = &bytes[rows_at..];
    let all_axes = vectors.iter().all(|s| axis_code(s.delta).is_some());
    let separated = vectors
        .windows(2)
        .all(|p| p[0].start[0] < p[1].start[0] && p[0].end()[0] <= p[1].start[0]);
    let (w_axes, w_free) = (widths(&vectors, true), widths(&vectors, false));
    let base = if all_axes { w_axes } else { w_free };
    let flags = u8::from(all_axes) | if separated { SEPARATE } else { 0 };
    let fits = |w: [u32; 4]| w[..3].iter().all(|&x| x <= 31) && w[3] <= 32;
    let mut files: Vec<Vec<u8>> = Vec::new();
    let mut build = |widths: [u32; 4], flags: u8, pad: u8| {
        let mut file = MAGIC.to_vec();
        file.extend(encode_prefix(&vectors, widths, flags, pad));
        file.extend_from_slice(rows);
        files.push(file);
    };
    // Wider than the values need, in the original mode.
    if !short && base.iter().all(|&w| w < 31) {
        build(
            [base[0] + 1, base[1] + 1, base[2] + 1, base[3] + 1],
            flags | dots,
            0,
        );
    }
    // Axis-aligned vectors written in the free mode.
    if all_axes {
        let mut w = w_free;
        w[2] = w[2].min(31);
        if fits(w) {
            build(w, flags & !AXES | dots, 0);
        }
    }
    // A tiny set without SHORT, or SHORT widths for a small non-axis set.
    if short {
        build(SHORT_WIDTHS, flags | dots, 0);
    } else if !all_axes && w_free.iter().zip(SHORT_WIDTHS).all(|(&a, b)| a <= b) {
        build(SHORT_WIDTHS, SHORT | dots, 0);
    }
    if fits(base) {
        // DOTS inverted, or claimed without any row.
        build(
            base,
            flags
                | if rows.is_empty() || !dots != 0 {
                    DOTS
                } else {
                    0
                },
            0,
        );
        // SEPARATE inverted.
        if vectors.len() > 1 {
            build(base, (flags ^ SEPARATE) | dots, 0);
        }
        // Nonzero padding behind the last vector.
        let padding = (8 - base.iter().sum::<u32>() * vectors.len() as u32 % 8) % 8;
        if padding > 0 {
            build(
                if short { SHORT_WIDTHS } else { base },
                flags | if short { SHORT } else { 0 } | dots,
                0xff,
            );
        }
    }
    for (i, file) in files.iter().enumerate() {
        line(out, &format!("p{i}:{family}"), file);
    }
    // A covered dot at a vector's start or end, and a touching collinear
    // continuation, are ink that normalization merges away.
    for (i, s) in vectors.iter().take(3).enumerate() {
        let mut covered = strokes.clone();
        covered.push(stroke(s.start[0], s.start[1], 0, 0));
        covered.push(stroke(s.end()[0], s.end()[1], 0, 0));
        raw(out, &format!("covered{i}:{family}"), &covered);
        let [u, v] = s.delta;
        let mut touching = strokes.clone();
        touching.push(Stroke {
            start: [s.start[0] + u, s.start[1] + v],
            delta: [u, v],
        });
        raw(out, &format!("touching{i}:{family}"), &touching);
    }
}

fn with_rows(r: &mut Rng, mut strokes: Vec<Stroke>, w: i64) -> Vec<Stroke> {
    for _ in 0..r.range(0, 12) {
        let x = r.range(0, w);
        strokes.push(if r.chance(50) {
            stroke(x, r.range(0, w), 0, 0)
        } else {
            stroke(x, r.range(0, w), r.range(0, w - x), 0)
        });
    }
    strokes
}

fn axis(r: &mut Rng) -> Vec<Stroke> {
    let w = r.range(4, 64);
    (0..r.range(1, 60))
        .map(|_| match r.below(3) {
            0 => {
                let y = r.range(0, w);
                stroke(r.range(0, w), y, 0, r.range(0, w - y))
            }
            1 => {
                let x = r.range(0, w);
                stroke(x, r.range(0, w), r.range(0, w - x), 0)
            }
            _ => stroke(r.range(0, w), r.range(0, w), 0, 0),
        })
        .collect()
}

fn slopes(r: &mut Rng) -> Vec<Stroke> {
    let n = r.range(1, 40);
    let v: Vec<Stroke> = (0..n)
        .map(|_| {
            let (dx, dy) = direction(r);
            let len = r.range(1, 4);
            stroke(r.range(0, 40), r.range(0, 40), dx * len, dy * len)
        })
        .collect();
    with_rows(r, v, 40)
}

// Several vectors leave each of a few shared starts. One pair has primitive
// directions whose order differs from the (dx, dy) order of the vectors.
fn shared_starts(r: &mut Rng) -> Vec<Stroke> {
    let mut strokes = vec![];
    for _ in 0..r.range(1, 4) {
        let (px, py) = (r.range(0, 20), r.range(0, 20));
        for _ in 0..r.range(2, 7) {
            let (dx, dy) = direction(r);
            let len = r.range(1, 4);
            strokes.push(stroke(px, py, dx * len, dy * len));
        }
    }
    if r.chance(50) {
        let (px, py) = (r.range(0, 20), r.range(0, 20));
        strokes.push(stroke(px, py, 2, 4));
        strokes.push(stroke(px, py, 3, 1));
    }
    with_rows(r, strokes, 24)
}

// Every vector starts on x=0; rows to the right may hold dots.
fn column(r: &mut Rng) -> Vec<Stroke> {
    let mut strokes = vec![];
    for _ in 0..r.range(1, 14) {
        let (dx, dy) = direction(r);
        let len = r.range(1, 3);
        strokes.push(stroke(0, r.range(0, 16), dx * len, dy * len));
    }
    for _ in 0..r.range(1, 5) {
        let (x, y) = (r.range(1, 20), r.range(0, 16));
        strokes.push(if r.chance(60) {
            stroke(x, y, 0, 0)
        } else {
            stroke(x, y, r.range(0, 8), 0)
        });
    }
    strokes
}

// Every vector starts on y=0, which selects the baseline index.
fn baseline(r: &mut Rng) -> Vec<Stroke> {
    (0..r.range(1, 14))
        .map(|_| {
            let (dx, dy) = direction(r);
            let len = r.range(1, 3);
            stroke(r.range(0, 16), 0, dx * len, dy.max(0) * len)
        })
        .collect()
}

// Touching and overlapping pieces of one line, with dots on and off it.
fn dense(r: &mut Rng) -> Vec<Stroke> {
    let mut strokes = vec![];
    for _ in 0..r.range(1, 6) {
        let (px, py) = (r.range(0, 12), r.range(0, 12));
        let (dx, dy) = direction(r);
        let total = r.range(2, 12);
        let mut t = 0;
        while t < total {
            let len = r.range(1, 5);
            let start = (t + r.range(-1, 1)).max(0);
            let end = (t + len).min(total);
            if start < end {
                strokes.push(stroke(
                    px + dx * start,
                    py + dy * start,
                    dx * (end - start),
                    dy * (end - start),
                ));
            }
            t += len;
        }
        for _ in 0..r.range(0, 4) {
            let t = r.range(0, total);
            strokes.push(stroke(px + dx * t, py + dy * t, 0, 0));
        }
    }
    with_rows(r, strokes, 16)
}

fn bigcoord(r: &mut Rng) -> Vec<Stroke> {
    let scale = [1_000, 100_000, 10_000_000, 700_000_000][r.below(4) as usize];
    (0..r.range(1, 6))
        .map(|_| {
            let (dx, dy) = direction(r);
            let len = r.range(1, 5);
            stroke(r.range(0, scale), r.range(0, scale), dx * len, dy * len)
        })
        .collect()
}

// Row instructions alone: short and long gaps and lengths, adjacent and
// skipped rows.
fn rows(r: &mut Rng) -> Vec<Stroke> {
    let mut strokes = vec![];
    let mut y = 0;
    for _ in 0..r.range(1, 30) {
        y += match r.below(4) {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => r.range(3, 40),
        };
        let mut x = r.range(0, 20);
        for _ in 0..r.range(1, 6) {
            let len = match r.below(4) {
                0 => r.range(0, 14),
                1 => r.range(14, 17),
                2 => r.range(17, 300),
                _ => 0,
            };
            strokes.push(stroke(x, y, len, 0));
            let gap = match r.below(4) {
                0 => r.range(1, 11),
                1 => r.range(11, 14),
                2 => r.range(14, 300),
                _ => 1,
            };
            x += len + gap;
        }
    }
    strokes
}

// A short row suffix after vectors at x=0: the bounded lookahead reads the
// dots, and dots beyond the vectors' reach switch to column indexing.
fn lookahead(r: &mut Rng) -> Vec<Stroke> {
    let mut strokes = vec![];
    for y in 0..r.range(1, 10) {
        let (dx, dy) = direction(r);
        let len = r.range(1, 3);
        strokes.push(stroke(0, y * r.range(1, 3), dx * len, dy * len));
    }
    for _ in 0..r.range(1, 16) {
        let (x, y) = (r.range(1, 60), r.range(0, 30));
        strokes.push(if r.chance(70) {
            stroke(x, y, 0, 0)
        } else {
            stroke(x, y, r.range(0, 12), 0)
        });
    }
    strokes
}

// Groups of vectors with disjoint X ranges, dots between them: the SEPARATE
// flag with dots to cover.
fn separate(r: &mut Rng) -> Vec<Stroke> {
    let mut strokes = vec![];
    let mut x = 0;
    for _ in 0..r.range(2, 8) {
        let (dx, dy) = fan_direction(r);
        let len = r.range(1, 3);
        strokes.push(stroke(x, r.range(0, 10), dx * len, dy * len));
        for _ in 0..r.range(0, 3) {
            let (dx, dy) = fan_direction(r);
            let len = r.range(1, 3);
            strokes.push(stroke(x, r.range(0, 10), dx * len, dy * len));
        }
        for _ in 0..r.range(0, 2) {
            strokes.push(stroke(x + r.range(0, 10), r.range(0, 12), 0, 0));
        }
        x += r.range(8, 14);
    }
    strokes
}

// A direction that recurs at a new start after a vertical interrupts it.
fn recur(r: &mut Rng) -> Vec<Stroke> {
    let mut strokes = vec![];
    let mut x = 0;
    for _ in 0..r.range(2, 10) {
        let y = r.range(0, 6);
        match r.below(3) {
            0 => strokes.push(stroke(x, y, 0, r.range(1, 4))),
            1 => {
                let (dx, dy) = fan_direction(r);
                let len = r.range(1, 3);
                strokes.push(stroke(x, y, dx * len, dy * len));
            }
            _ => strokes.push(stroke(x, y, 1, 1)),
        }
        if r.chance(30) {
            strokes.push(stroke(x + r.range(1, 6), r.range(0, 8), 0, 0));
        }
        x += r.range(1, 4);
    }
    strokes
}

fn dotsonly(r: &mut Rng) -> Vec<Stroke> {
    let mut strokes = vec![];
    let mut y = 0;
    for _ in 0..r.range(1, 20) {
        y += r.range(0, 3);
        let mut x = r.range(0, 4);
        for _ in 0..r.range(1, 8) {
            strokes.push(if r.chance(80) {
                stroke(x, y, 0, 0)
            } else {
                stroke(x, y, r.range(1, 5), 0)
            });
            x += r.range(1, 6);
        }
    }
    strokes
}

// Vectors share one column at x>0 while rows touch x=0: a zero step width
// without the column mode's guarantee that every vector starts at x=0.
fn samex(r: &mut Rng) -> Vec<Stroke> {
    let x = r.range(1, 8);
    let mut strokes = vec![];
    for _ in 0..r.range(2, 12) {
        let (dx, dy) = direction(r);
        let len = r.range(1, 3);
        strokes.push(stroke(x, r.range(0, 12), dx * len, dy * len));
    }
    for _ in 0..r.range(1, 6) {
        strokes.push(stroke(0, r.range(0, 12), r.range(0, 6), 0));
    }
    strokes
}

// One large coordinate among tiny vectors forces wide fields.
fn wide(r: &mut Rng) -> Vec<Stroke> {
    let scale = [100, 5000, 300_000, 50_000_000][r.below(4) as usize];
    let mut strokes = vec![stroke(0, 0, 1, 1), stroke(2, 1, 1, 2)];
    for _ in 0..r.range(0, 3) {
        let (dx, dy) = direction(r);
        let len = r.range(1, 3);
        strokes.push(stroke(
            r.range(0, scale),
            r.range(0, scale),
            dx * len,
            dy * len,
        ));
    }
    if r.chance(50) {
        strokes.push(stroke(r.range(0, 10), r.range(0, 10), 0, 0));
    }
    strokes
}

// One to three vectors sit at the SHORT width boundary.
fn tiny(r: &mut Rng) -> Vec<Stroke> {
    let mut strokes: Vec<Stroke> = (0..r.range(1, 4))
        .map(|_| {
            let (dx, dy) = direction(r);
            let len = r.range(1, 2);
            stroke(r.range(0, 4), r.range(0, 5), dx * len, dy * len)
        })
        .collect();
    if r.chance(50) {
        strokes.push(stroke(r.range(0, 6), r.range(0, 6), 0, 0));
    }
    strokes
}

// Thousands of strokes, optionally with dots far from every vector, so the
// scan checkpoints across many Validator rounds.
fn large(r: &mut Rng, dots: bool) -> Vec<Stroke> {
    let n = r.range(1500, 6000);
    let mut strokes: Vec<Stroke> = (0..n)
        .map(|_| {
            let (x, y) = (r.range(0, 3000), r.range(0, 3000));
            match r.below(if dots { 10 } else { 8 }) {
                0..=4 => stroke(x, y, r.range(1, 30), 0),
                5 => stroke(0, y, 0, r.range(1, 6)),
                6 => {
                    let (dx, dy) = direction(r);
                    stroke(0, y, dx * r.range(1, 2), dy * r.range(1, 2))
                }
                7 if dots => stroke(5000, 5000, 0, 0),
                _ => stroke(x, y, 0, r.range(1, 4)),
            }
        })
        .collect();
    if dots {
        for i in 0..r.range(5, 40) {
            strokes.push(stroke(5000 + i * 7, 5000, 0, 0));
        }
    }
    strokes
}

fn drawing(family: &str, r: &mut Rng) -> Vec<Stroke> {
    match family {
        "axis" => axis(r),
        "slopes" => slopes(r),
        "shared" => shared_starts(r),
        "column" => column(r),
        "baseline" => baseline(r),
        "dense" => dense(r),
        "bigcoord" => bigcoord(r),
        "rows" => rows(r),
        "lookahead" => lookahead(r),
        "separate" => separate(r),
        "recur" => recur(r),
        "dotsonly" => dotsonly(r),
        "samex" => samex(r),
        "wide" => wide(r),
        _ => tiny(r),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let seed: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let cases: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(120);
    let mut r = Rng(seed | 1);
    let mut out = Vec::new();
    const FAMILIES: [&str; 15] = [
        "axis",
        "slopes",
        "shared",
        "column",
        "baseline",
        "dense",
        "bigcoord",
        "rows",
        "lookahead",
        "separate",
        "recur",
        "dotsonly",
        "samex",
        "wide",
        "tiny",
    ];
    for i in 0..cases {
        let family = FAMILIES[i % FAMILIES.len()];
        emit(&mut out, family, &drawing(family, &mut r), &mut r, true);
    }
    for i in 0..cases / 10 {
        emit(&mut out, "large", &large(&mut r, i % 2 == 0), &mut r, false);
    }
    std::io::stdout().write_all(&out).unwrap();
}
