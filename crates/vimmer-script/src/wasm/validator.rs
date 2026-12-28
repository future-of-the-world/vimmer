//! Mirror scan.tolk's reservation, independent of current worker occupancy.
//! Counters come from validate_mint_vma. Only the bounded suffix of points
//! is needed to choose the compact Validator's indexing strategy.
use wasm_bindgen::prelude::wasm_bindgen;

#[derive(Default)]
struct Plan {
    cells: u64,
    baseline: bool,
    column_dots: bool,
    probes: u64,
}

fn plan(flags: u8, w: &[u32], compact: bool) -> Plan {
    let [rows, vectors, dots, _, _, _, a, b, c, d, tail] = std::array::from_fn(|i| u64::from(w[i]));
    if vectors == 0 {
        return Plan::default();
    }
    let axes = flags & 1 != 0;
    let separate = flags & 8 != 0;
    let choices = if axes { 3 } else { 1u64 << (c + d).min(32) };
    let inspected = dots > 0 && w.len() > 11 && rows <= if compact { 16 } else { 8 } && tail <= 64;
    let after_column = inspected && a == 0 && w[11] > 0;
    let mut probes = dots;
    if compact && inspected {
        let bounded = axes || tail.min(16) * choices <= 4 * vectors;
        let max_x = vectors * ((1 << a) - 1) + if axes { 1 << d } else { (1 << c) - 1 };
        let max_y = (1 << b) - 1 + (1 << d);
        let mut small = after_column && dots <= 8;
        for point in w[12..].as_chunks::<2>().0 {
            let (x, y) = (u64::from(point[0]), u64::from(point[1]));
            if bounded && (x > max_x || y > max_y) {
                probes = probes.saturating_sub(1);
            }
            small &= x < 32768 && y < 65536;
        }
        if small && probes > 4 {
            return Plan {
                cells: 2 * (vectors.min(choices) + 1 + tail),
                column_dots: true,
                ..Plan::default()
            };
        }
    }
    if dots > 0 && (!inspected || probes > 4) {
        let starts = if after_column { 1 } else { vectors };
        let positions = 32768.min(starts + tail);
        let cells = if axes {
            2 * vectors
        } else {
            2 * (vectors + vectors.div_ceil(8) + positions)
        };
        return Plan {
            cells,
            ..Plan::default()
        };
    }
    if !compact {
        let cells = if separate && (dots == 0 || a != 0) {
            0
        } else {
            2 * (vectors + 1)
        };
        return Plan {
            cells,
            ..Plan::default()
        };
    }
    let period = 1 + if axes { 0 } else { c } + b.max(d);
    let cells = if separate {
        0
    } else if c == 0 {
        2
    } else if a == 0 || b == 0 {
        2 * (1 + vectors.min(choices))
    } else {
        2 * vectors.min(choices.saturating_mul(1 << period.min(32)))
    };
    Plan {
        cells,
        baseline: b == 0 && a != 0 && !separate,
        probes,
        ..Plan::default()
    }
}

// Return the scan reservation and refundable execution allowance. TON
// framing depends on the final message and is counted by the cell codec.
#[wasm_bindgen]
pub fn validator_plan(bytes: &[u8], work: &[u32], compact: bool) -> Result<Vec<u64>, String> {
    if work.len() < 11
        || work[6..10].iter().any(|&width| width > 32)
        || work[..3].iter().any(|&count| count > 32768)
    {
        return Err("Invalid Validator work".into());
    }
    let [rows, vectors, dots, checks, line_entries, shared_starts] =
        std::array::from_fn(|i| u64::from(work[i]));
    let flags = bytes.get(5).copied().unwrap_or_default();
    let plan = plan(flags, work, compact);
    let axes = vectors != 0 && flags & 1 != 0;
    let separate = vectors != 0 && flags & 8 != 0;
    let direct = vectors != 0 && dots != 0 && rows <= 4;
    let index_dots = dots != 0 && !direct;
    let indexed = if index_dots {
        vectors
    } else if separate {
        0
    } else {
        line_entries
    };
    let mixed = vectors != 0 && index_dots && !axes;
    let size = bytes.len() as u64;
    let base = 340_000_000
        + 60_000 * size
        + 1_000_000 * size.div_ceil(127)
        + 245_000 * rows
        + 100_000 * (rows + vectors);
    let normal = 490_000 * vectors
        + if axes { 460_000 } else { 900_000 } * indexed
        + if direct {
            125_000 * vectors * dots
        } else {
            400_000 * checks
        }
        + if vectors != 0 && index_dots {
            480_000 * dots
        } else {
            0
        }
        + if mixed {
            1_300_000 * (rows + vectors)
        } else {
            0
        };
    let cost = if plan.baseline {
        550_000 * vectors + 1_200_000 * shared_starts + 125_000 * vectors * plan.probes
    } else if plan.column_dots {
        (1_880_000 + 125_000 * dots) * vectors
    } else {
        normal
    };
    Ok(vec![plan.cells, base + cost.min(normal)])
}
