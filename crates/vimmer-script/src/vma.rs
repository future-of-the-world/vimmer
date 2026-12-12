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

fn add_coordinate(x: i64, delta: i64) -> Result<i64, &'static str> {
    x.checked_add(delta)
        .and_then(|n| i32::try_from(n).ok())
        .map(i64::from)
        .ok_or("coordinate outside VMA range")
}
