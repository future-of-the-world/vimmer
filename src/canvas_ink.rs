//! Ordered, renderer-local index of the committed ink in moderately sized drawings.
//! Keep exact integer anchors: panning must not round a fractional stamp or tip twice.
use super::*;

const MAX_MARKS: usize = 65_536;

#[derive(Clone, Copy)]
enum Shape {
    Dot(Vec2),
    Edge(usize),
    Tip(usize, usize, f32),
}

impl Shape {
    fn order(self) -> usize {
        match self {
            Self::Dot(_) => 0,
            Self::Edge(d) | Self::Tip(d, _, _) => d + 1,
        }
    }

    fn points(self, p: Vec2) -> (Vec2, Vec2) {
        match self {
            Self::Dot(v) => (p + v, p + v),
            Self::Edge(d) => (p, p + direction(d)),
            Self::Tip(d, 0, t) => (p, p + direction(d) * t),
            Self::Tip(d, _, t) => (p + direction(d) * (1.0 - t), p + direction(d)),
        }
    }
}

fn direction(d: usize) -> Vec2 {
    let [x, y] = DIRECTIONS[d];
    Vec2::new(x as f32, y as f32)
}

type PhaseMarks = ([u8; 2], Vec<(Cell, Shape)>);

#[derive(Default)]
pub(crate) struct CanvasSampler {
    version: Option<(u64, u64)>,
    phases: Vec<PhaseMarks>,
}

impl CanvasSampler {
    pub(crate) fn sample(
        &mut self,
        ink: &Paths,
        attempt: u64,
        origin: Cell,
        bounds: [i32; 4],
    ) -> Vec<(Vec2, Vec2)> {
        let [l, r, b, t] = bounds.map(i64::from);
        let area = (r - l + 1).saturating_mul(t - b + 1);
        // Small views are cheaper to probe directly. Let the reference path handle
        // a view straddling a signed wrap, where world and local sort order differ.
        let world = origin[0]
            .checked_add(l)
            .zip(origin[0].checked_add(r))
            .zip(origin[1].checked_add(b).zip(origin[1].checked_add(t)));
        let Some(((left, right), (bottom, top))) =
            world.filter(|_| l <= r && b <= t && area > 11_000 && ink.vectors.is_empty())
        else {
            *self = Self::default();
            return ink.segments(origin, bounds);
        };
        let version = (attempt, ink.revision());
        if self.version != Some(version) {
            self.version = Some(version);
            self.phases.clear();
            self.build(ink);
        }
        if self.phases.is_empty() {
            return ink.segments(origin, bounds);
        }
        let mut out = Vec::new();
        for (phase, marks) in &self.phases {
            let shift = Vec2::new(phase[0] as f32, phase[1] as f32) * 0.5;
            let from = marks.partition_point(|(p, _)| p[0] < left);
            let to = marks.partition_point(|(p, _)| p[0] <= right);
            for &(cell, shape) in &marks[from..to] {
                if !(bottom..=top).contains(&cell[1]) {
                    continue;
                }
                let (a, b) = shape.points(Vec2::new(
                    (cell[0] - origin[0]) as f32,
                    (cell[1] - origin[1]) as f32,
                ));
                if *phase == [0, 0] {
                    out.push((a, b));
                } else if a != b {
                    out.push((a + shift, b + shift));
                }
            }
        }
        out
    }

    fn build(&mut self, ink: &Paths) {
        let phases = || {
            std::iter::once(([0, 0], ink))
                .chain(ink.shifted.iter().map(|(phase, p)| (*phase, p.as_ref())))
        };
        let slots: usize = phases()
            .map(|(_, p)| p.edges.capacity() + p.tips.capacity() + p.dots.capacity())
            .sum();
        if !(1024..=2 * MAX_MARKS).contains(&slots) {
            return;
        }
        let count = phases()
            .map(|(phase, p)| {
                p.edges.len()
                    + 2 * p.tips.len()
                    + if phase == [0, 0] {
                        p.dots.values().map(HashSet::len).sum::<usize>() + 1
                    } else {
                        0
                    }
            })
            .sum::<usize>();
        if count > MAX_MARKS {
            return;
        }
        for (phase, p) in phases() {
            let mut marks = Vec::new();
            if phase == [0, 0] {
                if !p.hide_spawn {
                    marks.push(([0, 0], Shape::Dot(Vec2::ZERO)));
                }
                for (&cell, dots) in &p.dots {
                    marks.extend(
                        dots.iter()
                            .map(|f| (cell, Shape::Dot(Vec2::from_array(f.map(f32::from_bits))))),
                    );
                }
            }
            let dir = |a: Cell, b: Cell| DIRECTIONS.iter().position(|&d| offset(a, d) == b);
            for &(a, b) in &p.edges {
                if let Some(d) = dir(a, b) {
                    marks.push((a, Shape::Edge(d)));
                }
            }
            for (&(a, b), tips) in &p.tips {
                if let Some(d) = dir(a, b) {
                    for (side, &t) in tips.iter().enumerate() {
                        if t > 0.0 {
                            marks.push((a, Shape::Tip(d, side, t)));
                        }
                    }
                }
            }
            // Stable ties retain the original spawn/dot order and the two tip sides.
            marks.sort_by_key(|(cell, shape)| (*cell, shape.order()));
            self.phases.push((phase, marks));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_wide_views_match_reference_including_dots_tips_and_phases() {
        let origin = [i64::MAX - 500, i64::MIN + 500];
        let mut ink = Paths::default();
        for y in 0..24 {
            ink.record(offset(origin, [-50, y]), [100, 0]);
        }
        for (i, d) in DIRECTIONS.iter().enumerate() {
            let a = offset(origin, [5 * i as i64, -5]);
            ink.record_progress(a, *d, 0.375);
            ink.record_progress(offset(a, *d), d.map(|x| -x), 0.25);
            ink.dot(a, Vec2::new(0.13, 0.83));
            ink.dot(a, Vec2::new(0.23, 0.17));
        }
        for half in [[0, 1], [1, 1], [1, 0]] {
            ink.record_exact(Position { cell: origin, half }, [11, -11], 0.92);
        }
        let mut cache = CanvasSampler::default();
        let bounds = [-98, 98, -49, 49];
        for pan in [[0, 0], [9, 7], [-120, -22], [480, 0], [0, 0]] {
            let center = offset(origin, pan);
            assert_eq!(
                cache.sample(&ink, 1, center, bounds),
                ink.segments(center, bounds)
            );
        }
        assert_eq!(cache.phases.len(), 4);
        ink.dot(origin, Vec2::new(0.7, 0.3));
        assert_eq!(
            cache.sample(&ink, 1, origin, bounds),
            ink.segments(origin, bounds)
        );
        let replacement = Paths {
            revision: ink.revision(),
            ..Paths::default()
        };
        assert_eq!(
            cache.sample(&replacement, 2, origin, bounds),
            replacement.segments(origin, bounds)
        );
        assert!(cache.phases.is_empty());
    }
}
