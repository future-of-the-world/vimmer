pub type Point = [i64; 2];
pub const AXES: [Point; 4] = [[1, 0], [0, 1], [1, 1], [1, -1]];
pub const MAGIC: &[u8] = b"VMA\x01";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stroke {
    pub start: Point,
    pub axis: usize,
    pub len: i64,
}

impl Stroke {
    pub fn end(self) -> Point {
        std::array::from_fn(|i| self.start[i] + AXES[self.axis][i] * self.len)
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
pub fn decode_vma(bytes: &[u8], limit: usize) -> Result<Vec<Stroke>, &'static str> {
    let mut bytes = bytes.strip_prefix(MAGIC).ok_or("not VMA version 1")?;
    let mut prev = [0i64; 2];
    let mut out = Vec::new();
    while !bytes.is_empty() {
        if out.len() == limit {
            return Err("too many strokes");
        }
        for x in &mut prev {
            let u = get(&mut bytes)?;
            let d = (u >> 1) as i64 ^ -((u & 1) as i64);
            *x = x.checked_add(d).ok_or("coordinate overflow")?;
            i32::try_from(*x).map_err(|_| "coordinate outside VMA range")?;
        }
        let op = get(&mut bytes)?;
        let (axis, len) = if op == 0 {
            (0, 0)
        } else {
            (((op - 1) % 4) as usize, ((op - 1) / 4 + 1) as i64)
        };
        let s = Stroke {
            start: prev,
            axis,
            len,
        };
        if s.end().iter().any(|&x| i32::try_from(x).is_err()) {
            return Err("endpoint outside VMA range");
        }
        out.push(s);
    }
    Ok(out)
}
