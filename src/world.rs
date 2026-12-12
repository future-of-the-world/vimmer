//! Stateless seeded terrain: rendering, collisions and mission search share the same cells.

use bevy::prelude::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};

pub type Cell = [i64; 2];

/// Exact half-cell position without doubling (and overflowing) world coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Position {
    pub cell: Cell,
    pub half: [u8; 2],
}

impl Position {
    pub fn whole(cell: Cell) -> Self {
        Self { cell, half: [0; 2] }
    }

    pub fn advance(self, halves: Cell) -> Self {
        let mut result = self;
        for (axis, delta) in halves.into_iter().enumerate() {
            let value = i64::from(self.half[axis]) + delta;
            result.cell[axis] = self.cell[axis].wrapping_add(value.div_euclid(2));
            result.half[axis] = value.rem_euclid(2) as u8;
        }
        result
    }

    pub fn fraction(self) -> Vec2 {
        Vec2::new(f32::from(self.half[0]), f32::from(self.half[1])) * 0.5
    }

    pub fn whole_cell(self) -> Option<Cell> {
        (self.half == [0; 2]).then_some(self.cell)
    }

    pub fn offset_label(self, target: Cell, axis: usize) -> String {
        let whole = target[axis].wrapping_sub(self.cell[axis]);
        Position::whole([whole, 0])
            .advance([-i64::from(self.half[axis]), 0])
            .axis_label(0)
    }

    pub fn axis_label(self, axis: usize) -> String {
        let value = self.cell[axis];
        if self.half[axis] == 0 {
            value.to_string()
        } else if value < 0 {
            format!("-{}.5", value.unsigned_abs() - 1)
        } else {
            format!("{value}.5")
        }
    }
}
pub const DEFAULT_SEED: u64 = 0x7669_6d6d_6572;
const CARDINAL: [Cell; 4] = [[-1, 0], [0, -1], [0, 1], [1, 0]];

#[derive(Clone, Debug)]
enum Layout {
    Procedural,
    Empty,
    Fixed(Arc<HashSet<Cell>>),
    #[cfg(test)]
    Blocks(HashSet<Cell>),
}

#[derive(Clone, Debug)]
pub struct Terrain {
    seed: u64,
    layout: Layout,
}

pub fn offset(cell: Cell, delta: Cell) -> Cell {
    [
        cell[0].wrapping_add(delta[0]),
        cell[1].wrapping_add(delta[1]),
    ]
}

pub fn relative(cell: Cell, origin: Cell) -> Vec2 {
    Vec2::new(
        cell[0].wrapping_sub(origin[0]) as f32,
        cell[1].wrapping_sub(origin[1]) as f32,
    )
}

pub fn mix(mut value: u64) -> u64 {
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

impl Terrain {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            layout: Layout::Procedural,
        }
    }

    /// An unbounded obstacle-free canvas, also useful for isolated motion tests.
    pub(crate) fn is_empty_layout(&self) -> bool {
        matches!(self.layout, Layout::Empty)
    }

    pub fn empty() -> Self {
        Self {
            seed: 0,
            layout: Layout::Empty,
        }
    }

    /// A finite authored floor plan. Everything outside its floor is solid.
    pub fn fixed(floor: impl IntoIterator<Item = Cell>) -> Self {
        Self {
            seed: 0,
            layout: Layout::Fixed(Arc::new(floor.into_iter().collect())),
        }
    }

    #[cfg(test)]
    pub fn blocks(cells: impl IntoIterator<Item = Cell>) -> Self {
        Self {
            seed: 0,
            layout: Layout::Blocks(cells.into_iter().collect()),
        }
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn blocked(&self, cell: Cell) -> bool {
        match &self.layout {
            Layout::Empty => false,
            Layout::Fixed(floor) => !floor.contains(&cell),
            #[cfg(test)]
            Layout::Blocks(blocks) => blocks.contains(&cell),
            Layout::Procedural => {
                // Quiet connected lanes every eight cells guarantee an infinite open network.
                // The origin and its neighbors are also safe on first launch.
                if cell[0].rem_euclid(8) == 0
                    || cell[1].rem_euclid(8) == 0
                    || cell.iter().all(|n| (-1..=1).contains(n))
                {
                    return false;
                }
                let hash = mix(self.seed
                    ^ (cell[0] as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    ^ (cell[1] as u64).wrapping_mul(0xd1b5_4a32_d192_ed03));
                hash % 100 < 15
            }
        }
    }

    /// Slide along the sole open axis when a diagonal starts beside a wall.
    /// Keep each animated move straight, checking every crossed cell/corner and
    /// stopping before the first obstacle rather than bending a boosted path.
    pub fn travel(&self, from: Cell, mut direction: Cell, distance: u32) -> Cell {
        debug_assert!(direction.iter().all(|n| (-1..=1).contains(n)));
        if direction[0] != 0 && direction[1] != 0 {
            let blocked_x = self.blocked(offset(from, [direction[0], 0]));
            let blocked_y = self.blocked(offset(from, [0, direction[1]]));
            match (blocked_x, blocked_y) {
                (true, false) => direction[0] = 0,
                (false, true) => direction[1] = 0,
                (true, true) => return [0, 0],
                (false, false) => {}
            }
        }
        // Empty canvases and the procedural world's guaranteed straight lanes
        // have no crossed obstacles. Avoid scanning billions of known-free cells
        // after a long charge; other paths retain exact swept collision checks.
        let clear = matches!(self.layout, Layout::Empty)
            || (matches!(self.layout, Layout::Procedural)
                && ((direction[1] == 0 && from[1].rem_euclid(8) == 0)
                    || (direction[0] == 0 && from[0].rem_euclid(8) == 0)));
        if clear {
            return direction.map(|axis| axis * i64::from(distance));
        }
        let mut at = from;
        let mut travelled = [0, 0];
        for _ in 0..distance {
            let next = offset(at, direction);
            if self.blocked(next)
                || (direction[0] != 0
                    && direction[1] != 0
                    && (self.blocked(offset(at, [direction[0], 0]))
                        || self.blocked(offset(at, [0, direction[1]]))))
            {
                break;
            }
            at = next;
            travelled[0] += direction[0];
            travelled[1] += direction[1];
        }
        travelled
    }

    /// Fractional positions occupy all adjacent cell centers. This conservative
    /// swept check keeps half-cell stops out of solid tiles and closed corners.
    fn blocked_position(&self, position: Position) -> bool {
        (0..=position.half[0]).any(|x| {
            (0..=position.half[1])
                .any(|y| self.blocked(offset(position.cell, [i64::from(x), i64::from(y)])))
        })
    }

    pub fn travel_vector(&self, from: Position, delta: Cell) -> Cell {
        if self.is_empty_layout() {
            return delta;
        }
        let [x, y] = delta.map(i64::abs);
        let length = x.max(y);
        // Keep existing wall slides and corner checks for ordinary movements.
        if x == 0 || y == 0 || x == y {
            return self.travel_halves(from, delta.map(i64::signum), length as u32);
        }
        // Sweep at half-cell resolution. Stop on the last exact lattice point
        // of the line, never on a rounded sample that would change its slope.
        let mut safe = [0; 2];
        let mut prev = [0; 2];
        for i in 1..=length {
            let at = delta.map(|n| n.signum() * ((n.abs() * i + length / 2) / length));
            if self.blocked_position(from.advance(at))
                || (at[0] != prev[0]
                    && at[1] != prev[1]
                    && (self.blocked_position(from.advance([prev[0], at[1]]))
                        || self.blocked_position(from.advance([at[0], prev[1]]))))
            {
                break;
            }
            if at[0] * delta[1] == at[1] * delta[0] {
                safe = at;
            }
            prev = at;
        }
        safe
    }

    pub fn travel_halves(&self, from: Position, mut direction: Cell, distance: u32) -> Cell {
        if from.half == [0; 2] && distance.is_multiple_of(2) {
            return self
                .travel(from.cell, direction, distance / 2)
                .map(|n| n * 2);
        }
        if direction[0] != 0 && direction[1] != 0 {
            let x = self.blocked_position(from.advance([direction[0], 0]));
            let y = self.blocked_position(from.advance([0, direction[1]]));
            match (x, y) {
                (true, false) => direction[0] = 0,
                (false, true) => direction[1] = 0,
                (true, true) => return [0; 2],
                (false, false) => {}
            }
        }
        let mut at = from;
        let mut travelled = [0; 2];
        for _ in 0..distance {
            let next = at.advance(direction);
            if self.blocked_position(next)
                || (direction[0] != 0
                    && direction[1] != 0
                    && (self.blocked_position(at.advance([direction[0], 0]))
                        || self.blocked_position(at.advance([0, direction[1]]))))
            {
                break;
            }
            at = next;
            for axis in 0..2 {
                travelled[axis] += direction[axis];
            }
        }
        travelled
    }

    /// Finite authored-level BFS. Validate before allocating; no wrapped neighbors
    /// or search outside the rectangle. Reachability need not retain parents.
    fn search_in_bounds(
        &self,
        from: Cell,
        target: Cell,
        bounds: [Cell; 2],
        retain_route: bool,
    ) -> Option<VecDeque<Cell>> {
        let [min, max] = bounds;
        let dimensions: [usize; 2] = std::array::from_fn(|axis| {
            usize::try_from(i128::from(max[axis]) - i128::from(min[axis]) + 1).unwrap_or(0)
        });
        if dimensions
            .iter()
            .any(|n| !(1..=crate::level::MAX_AXIS).contains(n))
        {
            return None;
        }
        let count = dimensions[0].checked_mul(dimensions[1])?;
        if count > crate::level::MAX_CELLS {
            return None;
        }
        let index = |cell: Cell| -> Option<usize> {
            if (0..2).any(|axis| cell[axis] < min[axis] || cell[axis] > max[axis]) {
                return None;
            }
            let x = usize::try_from(i128::from(cell[0]) - i128::from(min[0])).ok()?;
            let y = usize::try_from(i128::from(cell[1]) - i128::from(min[1])).ok()?;
            y.checked_mul(dimensions[0])?.checked_add(x)
        };
        let start = index(from)?;
        let goal = index(target)?;
        if self.blocked(from) || self.blocked(target) {
            return None;
        }
        let mut visited = vec![false; count];
        let mut parents = retain_route.then(|| vec![usize::MAX; count]);
        let mut queue = VecDeque::from([from]);
        visited[start] = true;
        while let Some(at) = queue.pop_front() {
            let at_index = index(at)?;
            if at_index == goal {
                let mut path = VecDeque::new();
                if let Some(parents) = parents {
                    let mut cursor = goal;
                    while cursor != start {
                        path.push_front([
                            min[0].checked_add((cursor % dimensions[0]) as i64)?,
                            min[1].checked_add((cursor / dimensions[0]) as i64)?,
                        ]);
                        cursor = parents[cursor];
                    }
                }
                return Some(path);
            }
            for direction in CARDINAL {
                let Some(x) = at[0].checked_add(direction[0]) else {
                    continue;
                };
                let Some(y) = at[1].checked_add(direction[1]) else {
                    continue;
                };
                let next = [x, y];
                let Some(next_index) = index(next) else {
                    continue;
                };
                if visited[next_index] || self.blocked(next) {
                    continue;
                }
                visited[next_index] = true;
                if let Some(parents) = &mut parents {
                    parents[next_index] = at_index;
                }
                queue.push_back(next);
            }
        }
        None
    }

    /// Stable cardinal route within the validated Levels envelope, excluding from.
    pub fn route_in_bounds(
        &self,
        from: Cell,
        target: Cell,
        bounds: [Cell; 2],
    ) -> Option<VecDeque<Cell>> {
        self.search_in_bounds(from, target, bounds, true)
    }

    pub fn reachable_in_bounds(&self, from: Cell, target: Cell, bounds: [Cell; 2]) -> bool {
        self.search_in_bounds(from, target, bounds, false).is_some()
    }

    fn flood(&self, origin: Cell, radius: u8) -> (Vec<Cell>, HashMap<Cell, Cell>) {
        let mut order = Vec::new();
        let mut parents = HashMap::new();
        if self.blocked(origin) {
            return (order, parents);
        }
        let mut queue = VecDeque::from([origin]);
        parents.insert(origin, origin);
        while let Some(at) = queue.pop_front() {
            order.push(at);
            for direction in CARDINAL {
                let next = offset(at, direction);
                if next
                    .iter()
                    .zip(origin)
                    .any(|(n, o)| n.wrapping_sub(o).unsigned_abs() > u64::from(radius))
                    || self.blocked(next)
                    || parents.contains_key(&next)
                {
                    continue;
                }
                parents.insert(next, at);
                queue.push_back(next);
            }
        }
        (order, parents)
    }

    /// Stable BFS order, not randomized HashMap iteration. Memory is bounded by the radius.
    pub fn reachable(&self, origin: Cell, radius: u8) -> Vec<Cell> {
        self.flood(origin, radius).0
    }

    /// Cardinal route for verification/autoplay. Gameplay does not auto-navigate.
    pub fn route(&self, from: Cell, target: Cell, radius: u8) -> Option<VecDeque<Cell>> {
        let (_, parents) = self.flood(from, radius);
        if !parents.contains_key(&target) {
            return None;
        }
        let mut path = VecDeque::new();
        let mut at = target;
        while at != from {
            path.push_front(at);
            at = parents[&at];
        }
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_routes_are_stable_cardinal_finite_and_checked() {
        let terrain = Terrain::empty();
        let bounds = [[0, 0], [83, 59]];
        let route = terrain.route_in_bounds([0, 0], [1, 1], bounds).unwrap();
        assert_eq!(route, VecDeque::from([[0, 1], [1, 1]]));
        assert_eq!(
            terrain.route_in_bounds([0, 0], [0, 0], bounds),
            Some(VecDeque::new())
        );
        for invalid in [
            [[1, 0], [0, 1]],
            [[0, 0], [84, 1]],
            [[0, 0], [83, 60]],
            [[i64::MIN, i64::MIN], [i64::MAX, i64::MAX]],
        ] {
            assert!(terrain.route_in_bounds([0, 0], [1, 1], invalid).is_none());
        }
        assert!(terrain.route_in_bounds([-1, 0], [1, 1], bounds).is_none());
        assert!(terrain.route_in_bounds([0, 0], [84, 0], bounds).is_none());
        let wall = Terrain::blocks([[1, 0], [1, 1], [1, 2]]);
        assert!(
            wall.route_in_bounds([0, 1], [2, 1], [[0, 0], [2, 2]])
                .is_none()
        );
        assert!(!wall.reachable_in_bounds([0, 1], [2, 1], [[0, 0], [2, 2]]));
        assert!(wall.route_in_bounds([1, 1], [1, 1], bounds).is_none());
        for base in [i64::MIN, i64::MAX - 2] {
            let bounds = [[base, base], [base + 2, base + 2]];
            let path = terrain
                .route_in_bounds([base, base], [base + 2, base + 2], bounds)
                .unwrap();
            assert_eq!(path.len(), 4);
            assert!(terrain.reachable_in_bounds([base, base], [base + 2, base + 2], bounds));
        }
    }

    #[test]
    fn vectors_sweep_the_straight_line_not_the_authored_corner() {
        let start = Position::whole([0, 0]);
        assert_eq!(
            Terrain::blocks([[0, 4]]).travel_vector(start, [4, 8]),
            [4, 8]
        );
        assert_eq!(
            Terrain::blocks([[2, 4]]).travel_vector(start, [4, 8]),
            [3, 6] // (1.5, 3) is the last unblocked half-cell on the line.
        );
        assert_eq!(
            Terrain::blocks([[0, 1]]).travel_vector(start, [4, 8]),
            [0, 0]
        );
    }

    #[test]
    fn half_travel_sweeps_blocks_corners_slides_and_fractional_starts() {
        for direction in [[1, 0], [-1, 0], [0, 1], [0, -1], [1, 1], [-1, -1]] {
            let from = Position::whole([0, 0]);
            let wall = direction.map(|n| n * 3);
            let terrain = Terrain::blocks([wall]);
            assert_eq!(
                terrain.travel_halves(from, direction, 999),
                direction.map(|n| n * 4)
            );
            let half = from.advance(direction);
            assert_eq!(
                terrain.travel_halves(half, direction, 998),
                direction.map(|n| n * 3)
            );
            assert_eq!(
                Terrain::blocks([direction]).travel_halves(from, direction, 1),
                [0; 2]
            );
        }
        let terrain = Terrain::blocks([[1, 0]]);
        assert_eq!(
            terrain.travel_halves(Position::whole([0, 0]), [1, 1], 3),
            [0, 3]
        );
        let from = Position {
            cell: [0, 1],
            half: [1, 0],
        };
        assert_eq!(terrain.travel_halves(from, [0, -1], 1), [0; 2]);
        assert_eq!(terrain.travel_halves(from, [0, 1], 1), [0, 1]);
    }

    #[test]
    fn exact_half_positions_format_negative_axes_and_wrap_without_losing_precision() {
        let p = Position::whole([i64::MAX, i64::MIN]).advance([1, -1]);
        assert_eq!(p.axis_label(0), format!("{}.5", i64::MAX));
        assert_eq!(p.axis_label(1), format!("{}.5", i64::MAX));
        assert_eq!(
            Position::whole([0, -2]).advance([-1, 1]).axis_label(0),
            "-0.5"
        );
        assert_eq!(
            Position::whole([0, -2]).advance([-1, 1]).axis_label(1),
            "-1.5"
        );
        assert_eq!(p.advance([-1, 1]), Position::whole([i64::MAX, i64::MIN]));
    }

    #[test]
    fn terrain_is_seeded_stable_and_works_at_negative_coordinates() {
        let a = Terrain::new(DEFAULT_SEED);
        let b = Terrain::new(DEFAULT_SEED);
        let other = Terrain::new(DEFAULT_SEED + 1);
        let mut blocks = 0;
        let mut differences = 0;
        for x in -40..40 {
            for y in -40..40 {
                let cell = [x, y];
                assert_eq!(a.blocked(cell), b.blocked(cell));
                blocks += usize::from(a.blocked(cell));
                differences += usize::from(a.blocked(cell) != other.blocked(cell));
                if x % 8 == 0 || y % 8 == 0 {
                    assert!(!a.blocked(cell));
                }
            }
        }
        assert!(blocks > 400 && blocks < 1100);
        assert!(differences > 100);
        for x in -1..=1 {
            for y in -1..=1 {
                assert!(!a.blocked([x, y]));
            }
        }
    }

    #[test]
    fn boosted_moves_stop_before_the_first_block_in_all_directions() {
        for direction in [
            [-1, 0],
            [1, 0],
            [0, -1],
            [0, 1],
            [-1, -1],
            [-1, 1],
            [1, -1],
            [1, 1],
        ] {
            let wall = [direction[0] * 3, direction[1] * 3];
            let world = Terrain::blocks([wall]);
            assert_eq!(
                world.travel([0, 0], direction, 9),
                [direction[0] * 2, direction[1] * 2]
            );
            assert_eq!(world.travel([0, 0], direction, 1), direction);
        }
    }

    #[test]
    fn long_boosts_check_distant_walls_corners_and_slides_without_truncation() {
        for x in [-1, 1] {
            for y in [-1, 1] {
                assert_eq!(
                    Terrain::blocks([[x * 301, y * 301]]).travel([0, 0], [x, y], 1000),
                    [x * 300, y * 300]
                );
                assert_eq!(
                    Terrain::blocks([[x * 301, y * 300]]).travel([0, 0], [x, y], 1000),
                    [x * 300, y * 300]
                );
                assert_eq!(
                    Terrain::blocks([[x, 0], [0, y * 301]]).travel([0, 0], [x, y], 1000),
                    [0, y * 300]
                );
            }
        }
        let fixed = Terrain::fixed((0..64).map(|x| [x, 0]));
        assert_eq!(fixed.travel([0, 0], [1, 0], u32::MAX), [63, 0]);
    }

    #[test]
    fn numeric_ceiling_travel_is_fast_on_known_clear_terrain_and_still_hits_blocks() {
        let distance = i64::from(u32::MAX);
        for direction in [[1, 0], [-1, 0], [0, 1], [0, -1], [1, 1], [-1, -1]] {
            assert_eq!(
                Terrain::empty().travel([0, 0], direction, u32::MAX),
                direction.map(|axis| axis * distance)
            );
        }
        let world = Terrain::new(DEFAULT_SEED);
        for (from, direction) in [
            ([13, 8], [1, 0]),
            ([-13, -8], [-1, 0]),
            ([8, 13], [0, 1]),
            ([-8, -13], [0, -1]),
        ] {
            assert_eq!(
                world.travel(from, direction, u32::MAX),
                direction.map(|axis| axis * distance)
            );
        }
        let short = world.travel([1, 1], [1, 0], 1000);
        assert!(short[0] < 1000);
        assert_eq!(world.travel([1, 1], [1, 0], u32::MAX), short);
    }

    #[test]
    fn diagonals_slide_along_the_open_axis_in_all_four_quadrants() {
        for x in [-1, 1] {
            for y in [-1, 1] {
                assert_eq!(
                    Terrain::blocks([[x, 0]]).travel([0, 0], [x, y], 9),
                    [0, y * 9]
                );
                assert_eq!(
                    Terrain::blocks([[0, y]]).travel([0, 0], [x, y], 9),
                    [x * 9, 0]
                );
                assert_eq!(
                    Terrain::blocks([[x, 0], [0, y]]).travel([0, 0], [x, y], 9),
                    [0, 0]
                );
                assert_eq!(Terrain::blocks([[x, y]]).travel([0, 0], [x, y], 9), [0, 0]);
            }
        }
    }

    #[test]
    fn sliding_boosts_stop_before_blocks_and_do_not_cut_corners_mid_move() {
        assert_eq!(
            Terrain::blocks([[1, 0], [0, 3]]).travel([0, 0], [1, 1], 9),
            [0, 2]
        );
        assert_eq!(Terrain::blocks([[2, 1]]).travel([0, 0], [1, 1], 9), [1, 1]);
    }

    #[test]
    fn routes_are_bounded_cardinal_and_never_cross_blocks() {
        for seed in 0..12 {
            let world = Terrain::new(seed);
            for target in [[16, 0], [0, -16], [-8, 11], [19, 8]] {
                if world.blocked(target) {
                    continue;
                }
                if let Some(route) = world.route([0, 0], target, 24) {
                    assert!(!route.is_empty());
                    assert!(route.len() <= 49 * 49);
                    let mut at = [0, 0];
                    for next in route {
                        let d = relative(next, at);
                        assert_eq!(d.x.abs() + d.y.abs(), 1.0);
                        assert!(!world.blocked(next));
                        at = next;
                    }
                    assert_eq!(at, target);
                } else {
                    assert!(target[0] % 8 != 0 && target[1] % 8 != 0);
                }
            }
        }
    }
}
