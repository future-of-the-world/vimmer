//! Cache whole, unclipped strokes away from the paper edge. The fringe always
//! goes through the normal compositor, so its clipping and caps cannot drift.
use super::*;

type Segment = (Vec2, Vec2);
const PAN_CELLS: f32 = 12.0;

#[derive(Default)]
pub(super) struct Interior {
    basis: Option<Projection>,
    marks: Vec<Segment>,
    scratch: Vec<Segment>,
    pub offset: Vec2,
}

impl Interior {
    pub fn active(&self) -> bool {
        self.basis.is_some()
    }

    /// Relative integer origins are exact even at the signed world seam. Only
    /// convert nearby origins to floats. A far jump starts a new interior.
    fn alignment(base: Projection, p: Projection) -> Option<(Vec2, Vec2)> {
        if p.pitch != base.pitch || p.content != base.content {
            return None;
        }
        let d = [
            p.origin[0].wrapping_sub(base.origin[0]),
            p.origin[1].wrapping_sub(base.origin[1]),
        ];
        if d.iter().any(|d| d.unsigned_abs() > 4096) {
            return None;
        }
        let delta = Vec2::new(d[0] as f32, d[1] as f32);
        let shift = grid(p).cell(p.origin) - grid(base).cell(base.origin) - delta * p.pitch;
        (shift.abs().max_element() <= PAN_CELLS * p.pitch).then_some((delta, shift))
    }

    /// The caller uploads the interior only on `Some`. Comparing the actual
    /// ordered segments also catches local edits without invalidating the
    /// interior for a change that only touched the fringe.
    pub fn split(
        &mut self,
        p: Projection,
        trace: &[Segment],
        fringe: &mut Vec<Segment>,
    ) -> Option<[Geometry; 2]> {
        let aligned = self.basis.and_then(|base| Self::alignment(base, p));
        if aligned.is_none() {
            self.basis = Some(p);
        }
        let base = self.basis.unwrap();
        let (delta, shift) = aligned.unwrap_or_default();
        self.offset = shift;
        let g = grid(base);
        let origin = g.cell(base.origin);
        // In addition to travel, leave room for the halo's square cap in both axes.
        let inset = Vec2::splat(PAN_CELLS * base.pitch + 8.0);
        let low = (base.content.min + inset - origin) / base.pitch;
        let high = (base.content.max - inset - origin) / base.pitch;
        self.scratch.clear();
        for &(a, b) in trace {
            let (x, y) = (a + delta, b + delta);
            if x.min(y).cmpge(low).all()
                && x.max(y).cmple(high).all()
                && x - delta == a
                && y - delta == b
            {
                self.scratch.push((x, y));
            } else {
                fringe.push((a, b));
            }
        }
        if aligned.is_some() && self.scratch == self.marks {
            return None;
        }
        std::mem::swap(&mut self.scratch, &mut self.marks);
        Some(map_ink::layers(g, &self.marks, base.content, base.sample_count()).0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuses_only_unclipped_geometry_across_a_wrapped_camera_move() {
        let p = Projection {
            origin: [i64::MAX, 0],
            center: Vec2::ZERO,
            pitch: 4.0,
            content: Rect::from_corners(Vec2::splat(-200.0), Vec2::splat(200.0)),
            dimensions: None,
        };
        let marks = [
            (Vec2::new(1.0, 0.0), Vec2::new(2.0, 1.0)),
            (Vec2::splat(0.375), Vec2::splat(0.375)),
            (Vec2::new(47.0, 0.0), Vec2::new(48.0, 0.0)),
        ];
        let mut cache = Interior::default();
        let mut fringe = Vec::new();
        let baked = cache.split(p, &marks, &mut fringe).unwrap();
        assert_eq!(fringe, marks[2..]);
        let moved = Projection {
            origin: [i64::MIN, 0],
            center: Vec2::new(0.125, -0.375),
            ..p
        };
        let mut trace = marks.map(|(a, b)| (a - Vec2::X, b - Vec2::X));
        fringe.clear();
        assert!(cache.split(moved, &trace, &mut fringe).is_none());
        assert_eq!(fringe, trace[2..]);
        let (fresh, _) = map_ink::layers(
            grid(moved),
            &trace[..2],
            moved.content,
            moved.sample_count(),
        );
        for (old, new) in baked.iter().zip(fresh) {
            assert_eq!(old.indices, new.indices);
            assert_eq!(old.colors, new.colors);
            assert_eq!(old.positions.len(), new.positions.len());
            for (a, b) in old.positions.iter().zip(new.positions) {
                assert!(
                    (Vec2::new(a[0], a[1]) + cache.offset - Vec2::new(b[0], b[1])).length()
                        < 0.0001
                );
            }
        }
        trace[2].1.x += 0.5;
        assert!(cache.split(moved, &trace, &mut Vec::new()).is_none());
        trace[0].1.x += 0.5;
        assert!(cache.split(moved, &trace, &mut Vec::new()).is_some());
        for changed in [
            Projection {
                pitch: 9.0,
                ..moved
            },
            Projection {
                origin: [123, 456],
                ..moved
            },
        ] {
            assert!(cache.split(changed, &trace, &mut Vec::new()).is_some());
            assert_eq!(cache.offset, Vec2::ZERO);
        }
    }
}
