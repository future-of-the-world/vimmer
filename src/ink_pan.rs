//! A bounded whole-drawing cache for settled ink in wide Canvas views.
use super::{Cell, Paths};

pub(super) type Bounds = [i32; 4];
type Version = (u64, u64, Cell);
const MAX_MARKS: usize = 32 * 1024;
const MAX_SLOTS: usize = MAX_MARKS * 4;
const MAX_AREA: i32 = 128 * 1024;
const MAX_DISTANCE: i64 = 2048;

#[derive(Default)]
pub(super) struct Overview {
    checked: Option<(Version, Option<Bounds>)>,
}

impl Overview {
    pub(super) fn desktop_bounds(
        &mut self,
        motion: &super::Motion,
        attempt: u64,
        origin: Cell,
        bounds: Bounds,
        cached: Option<(u64, u64, Cell, Bounds)>,
    ) -> Option<Bounds> {
        // Promote a viewport mesh only when the view changes over unchanged
        // ink. A pause between steps shouldn't upload the whole drawing.
        let (scene, revision, base, old) = cached?;
        let version = (attempt, motion.ink.revision(), origin);
        if (scene, revision, base) != version || old == bounds {
            return None;
        }
        if motion.moving() || motion.replaying() {
            // Keep an already complete mesh until the stroke actually changes.
            return (self.checked == Some((version, Some(old)))).then_some(old);
        }
        self.bounds(&motion.ink, attempt, origin)
    }

    pub(super) fn bounds(&mut self, ink: &Paths, attempt: u64, origin: Cell) -> Option<Bounds> {
        let version = (attempt, ink.revision(), origin);
        if let Some((old, bounds)) = self.checked
            && old == version
        {
            return bounds;
        }
        let bounds = crate::profile::timed(crate::profile::Stage::WorldInkSample, || {
            bounded_anchors(ink, origin)
        });
        self.checked = Some((version, bounds));
        bounds
    }
}

pub(super) fn contains(outer: Bounds, inner: Bounds) -> bool {
    inner[0] > inner[1]
        || (outer[0] <= inner[0]
            && outer[1] >= inner[1]
            && outer[2] <= inner[2]
            && outer[3] >= inner[3])
}

fn bounded_anchors(ink: &Paths, origin: Cell) -> Option<Bounds> {
    if !ink.vectors.is_empty() {
        return None;
    }
    let mut bounds = [i32::MAX, i32::MIN, i32::MAX, i32::MIN];
    let mut slots = 0;
    let mut marks = 0;
    for (phase, path) in std::iter::once(ink)
        .chain(ink.shifted.values().map(Box::as_ref))
        .enumerate()
    {
        // Bound both the retained geometry and the cost of walking sparsely
        // populated hash tables. Tips may yield two independent segments.
        let spawn = phase == 0 && !path.hide_spawn;
        slots += path.edges.capacity() + path.tips.capacity() + path.dots.capacity();
        marks += path.edges.len() + 2 * path.tips.len() + usize::from(spawn);
        if slots > MAX_SLOTS || marks > MAX_MARKS {
            return None;
        }
        for dots in path.dots.values() {
            slots += dots.capacity();
            marks += dots.len();
            if slots > MAX_SLOTS || marks > MAX_MARKS {
                return None;
            }
        }
        for cell in path
            .edges
            .iter()
            .map(|&(a, _)| a)
            .chain(path.tips.keys().map(|&(a, _)| a))
            .chain(path.dots.keys().copied())
            .chain(spawn.then_some([0, 0]))
        {
            let local = [
                cell[0].wrapping_sub(origin[0]),
                cell[1].wrapping_sub(origin[1]),
            ];
            if local.iter().any(|v| v.unsigned_abs() > MAX_DISTANCE as u64) {
                return None;
            }
            let [x, y] = local.map(|v| v as i32);
            bounds[0] = bounds[0].min(x);
            bounds[1] = bounds[1].max(x);
            bounds[2] = bounds[2].min(y);
            bounds[3] = bounds[3].max(y);
        }
    }
    if bounds[0] > bounds[1] {
        return Some([0, -1, 0, -1]); // Empty ink is also independent of the view.
    }
    ((bounds[1] - bounds[0] + 1) * (bounds[3] - bounds[2] + 1) <= MAX_AREA).then_some(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Position, offset};
    use bevy::math::Vec2;

    #[test]
    fn overview_covers_exact_reference_marks_even_across_cell_wrap() {
        let origin = [i64::MAX - 2, i64::MIN + 2];
        let mut ink = Paths::without_spawn();
        ink.record(offset(origin, [-3, 5]), [9, 0]);
        ink.record_progress(origin, [0, -2], 0.27);
        ink.dot(offset(origin, [8, 3]), Vec2::new(0.13, 0.87));
        ink.record_exact(
            Position {
                cell: offset(origin, [5, -8]),
                half: [1, 1],
            },
            [4, -4],
            0.7,
        );
        let bounds = Overview::default().bounds(&ink, 1, origin).unwrap();
        let all = [-32, 32, -32, 32];
        assert!(contains(all, bounds));
        assert_eq!(ink.visible(origin, bounds), ink.visible(origin, all));
    }

    #[test]
    fn clear_new_attempt_and_new_origin_cannot_reuse_old_bounds() {
        let mut ink = Paths::without_spawn();
        let mut overview = Overview::default();
        ink.dot([12, 4], Vec2::ZERO);
        assert_eq!(overview.bounds(&ink, 1, [0, 0]), Some([12, 12, 4, 4]));
        assert_eq!(overview.bounds(&ink, 1, [10, 0]), Some([2, 2, 4, 4]));
        let mut other = Paths::without_spawn();
        other.dot([-6, 8], Vec2::ZERO);
        assert_eq!(other.revision(), ink.revision());
        assert_eq!(overview.bounds(&other, 2, [10, 0]), Some([-16, -16, 8, 8]));
        other.clear();
        assert_eq!(overview.bounds(&other, 2, [10, 0]), Some([0, -1, 0, -1]));
    }

    #[test]
    fn oversized_or_far_ink_keeps_the_viewport_path() {
        let mut ink = Paths::without_spawn();
        ink.record([-512, 0], [1, 0]);
        ink.record([512, 512], [1, 0]);
        assert_eq!(bounded_anchors(&ink, [0, 0]), None);
        ink.clear();
        ink.dot([MAX_DISTANCE + 1, 0], Vec2::ZERO);
        assert_eq!(bounded_anchors(&ink, [0, 0]), None);
        ink.clear();
        for y in 0..192 {
            ink.record([0, y], [192, 0]);
        }
        assert_eq!(bounded_anchors(&ink, [0, 0]), None);
    }
}
