//! The simulation: the pheromone [`Field`], the [`Agent`]s that move over
//! it, and the [`World`] that ties them together with food and toxins.
//!
//! Agents only perceive the world through the small [`Terrain`] trait, so
//! they cannot see the map, the food or each other: just local scent.
//! The world advances everything one tick at a time with [`World::step`].

use std::cell::Cell;
use std::f32::consts::TAU;

use rand::{RngExt, SeedableRng, rngs::StdRng};

use crate::{Pos, SimParams};

// ========================================================================
// Field: a 2D grid of values with diffusion and decay
// ========================================================================

/// A `width × height` grid of scalar values, stored row by row.
///
/// The simulation uses one `Field` for the pheromone trail and one for
/// toxin repellent. Continuous coordinates map onto cells by flooring:
/// the point `(2.7, 0.1)` lies in cell `(2, 0)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    width: usize,
    height: usize,
    data: Vec<f32>,
}

impl Field {
    /// Creates a field of the given size filled with zeros.
    ///
    /// # Panics
    ///
    /// Panics if either dimension is zero.
    pub fn new(width: usize, height: usize) -> Self {
        assert!(width > 0 && height > 0, "field dimensions must be nonzero");
        Field {
            width,
            height,
            data: vec![0.0; width * height],
        }
    }

    /// Number of columns.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Number of rows.
    pub fn height(&self) -> usize {
        self.height
    }

    /// Returns `true` if `pos` lies inside the field.
    pub fn contains(&self, pos: Pos) -> bool {
        pos.x < self.width && pos.y < self.height
    }

    fn index(&self, pos: Pos) -> usize {
        assert!(self.contains(pos), "position {pos:?} outside field");
        pos.y * self.width + pos.x
    }

    /// Returns the value at `pos`.
    ///
    /// # Panics
    ///
    /// Panics if `pos` is outside the field.
    pub fn get(&self, pos: Pos) -> f32 {
        self.data[self.index(pos)]
    }

    /// Sets the value at `pos`.
    ///
    /// # Panics
    ///
    /// Panics if `pos` is outside the field.
    pub fn set(&mut self, pos: Pos, value: f32) {
        let i = self.index(pos);
        self.data[i] = value;
    }

    /// Adds `amount` to the value at `pos`.
    ///
    /// # Panics
    ///
    /// Panics if `pos` is outside the field.
    pub fn add(&mut self, pos: Pos, amount: f32) {
        let i = self.index(pos);
        self.data[i] += amount;
    }

    /// Sets every cell to `value`.
    pub fn fill(&mut self, value: f32) {
        self.data.fill(value);
    }

    /// Returns the cell containing the continuous point `(x, y)`, or
    /// `None` if the point is outside the field.
    pub fn cell_at(&self, x: f32, y: f32) -> Option<Pos> {
        if x < 0.0 || y < 0.0 || x.is_nan() || y.is_nan() {
            return None;
        }
        let pos = Pos::new(x as usize, y as usize);
        self.contains(pos).then_some(pos)
    }

    /// All values in row-major order.
    pub fn values(&self) -> &[f32] {
        &self.data
    }

    /// Performs one diffusion and decay step.
    ///
    /// Each cell first moves a fraction `diffuse` of the way toward the
    /// mean of its 3×3 neighborhood (neighbors outside the field are
    /// ignored), then the result is multiplied by `1 - decay`. `scratch`
    /// is a reusable buffer, so the per-tick update allocates nothing once
    /// it has grown to the field's size.
    pub fn diffuse_decay(&mut self, scratch: &mut Vec<f32>, diffuse: f32, decay: f32) {
        let (w, h) = (self.width, self.height);
        scratch.clear();
        scratch.resize(w * h, 0.0);
        let keep = 1.0 - decay;
        for y in 0..h {
            let (y0, y1) = (y.saturating_sub(1), (y + 1).min(h - 1));
            for x in 0..w {
                let (x0, x1) = (x.saturating_sub(1), (x + 1).min(w - 1));
                let mut sum = 0.0;
                for ny in y0..=y1 {
                    let row = &self.data[ny * w + x0..=ny * w + x1];
                    sum += row.iter().sum::<f32>();
                }
                let count = ((x1 - x0 + 1) * (y1 - y0 + 1)) as f32;
                let old = self.data[y * w + x];
                scratch[y * w + x] = (old + diffuse * (sum / count - old)) * keep;
            }
        }
        std::mem::swap(&mut self.data, scratch);
    }
}

// ========================================================================
// Agents: the sense / rotate / move rule
// ========================================================================

/// What an agent can perceive about its surroundings.
///
/// An agent sees nothing but this interface: it has no notion of the
/// map, food sources or other agents. That locality is what makes the
/// resulting network *emergent*. The [`World`] implements
/// this over its pheromone and toxin fields; tests use simple mocks.
pub trait Terrain {
    /// The attractiveness of the point `(x, y)`, or `None` if the point is
    /// outside the world.
    fn scent(&self, x: f32, y: f32) -> Option<f32>;

    /// Asks to move an agent from `from` to `to` and returns whether the
    /// move is allowed. The world allows it only if `to` is on the map, not
    /// a toxin, and in the agent's own cell or an empty one (one agent per
    /// cell), and then records the move.
    fn try_enter(&self, from: (f32, f32), to: (f32, f32)) -> bool;
}

/// One slime mold particle with a continuous position and heading.
///
/// The heading is in radians, measured clockwise from the positive x
/// axis on screen (because `y` grows downward).
#[derive(Debug)]
pub struct Agent {
    /// Horizontal position, in cells.
    pub x: f32,
    /// Vertical position, in cells.
    pub y: f32,
    /// Direction of travel, in radians.
    pub heading: f32,
}

impl Agent {
    /// Creates an agent at `(x, y)` facing `heading`.
    pub fn new(x: f32, y: f32, heading: f32) -> Self {
        Agent { x, y, heading }
    }

    /// Reads the terrain at `sensor_distance` ahead, rotated by `offset`
    /// from the current heading. Points outside the world read as zero
    /// (no scent). Reading them as strongly negative made agents slide
    /// along the walls and turn the border into a highway, so the world
    /// discourages edges with a soft repellent band instead (see
    /// [`SimParams::edge_band`]).
    fn sense<T: Terrain>(&self, terrain: &T, params: &SimParams, offset: f32) -> f32 {
        let angle = self.heading + offset;
        let sx = self.x + angle.cos() * params.sensor_distance;
        let sy = self.y + angle.sin() * params.sensor_distance;
        terrain.scent(sx, sy).unwrap_or(0.0)
    }

    /// Applies the rotation rule from three sensor readings.
    ///
    /// * Front strongest: keep going.
    /// * Front weakest: turn left or right at random.
    /// * Otherwise: turn toward the stronger side.
    fn rotate(&mut self, left: f32, front: f32, right: f32, turn: f32, rng: &mut StdRng) {
        if front > left && front > right {
            // Keep heading.
        } else if front < left && front < right {
            self.heading += if rng.random_bool(0.5) { turn } else { -turn };
        } else if left > right {
            self.heading -= turn;
        } else if right > left {
            self.heading += turn;
        }
    }

    /// Advances the agent by one tick: sense, rotate, then try to move.
    ///
    /// Returns the cell the agent moved into, where the caller should
    /// deposit pheromone. If the terrain refuses the move (off the map, a
    /// toxin, or a cell taken by another agent), the agent stays put, picks
    /// a random new heading and `None` is returned.
    pub fn step<T: Terrain>(
        &mut self,
        terrain: &T,
        params: &SimParams,
        rng: &mut StdRng,
    ) -> Option<Pos> {
        let left = self.sense(terrain, params, -params.sensor_angle);
        let front = self.sense(terrain, params, 0.0);
        let right = self.sense(terrain, params, params.sensor_angle);
        self.rotate(left, front, right, params.turn_angle, rng);
        if params.wander > 0.0 {
            self.heading += rng.random_range(-params.wander..=params.wander);
        }
        self.heading = self.heading.rem_euclid(TAU);

        let nx = self.x + self.heading.cos() * params.step_size;
        let ny = self.y + self.heading.sin() * params.step_size;
        if terrain.try_enter((self.x, self.y), (nx, ny)) {
            self.x = nx;
            self.y = ny;
            (nx >= 0.0 && ny >= 0.0).then(|| Pos::new(nx as usize, ny as usize))
        } else {
            self.heading = rng.random_range(0.0..TAU);
            None
        }
    }
}

// ========================================================================
// World: the full simulation state and tick
// ========================================================================

/// The role a food source plays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FoodKind {
    /// A fixed objective the network must connect. Cities are generated
    /// by the [`Game`](crate::Game) and cannot be removed by the player.
    City,
    /// A food lure placed by the player to steer growth.
    Lure,
}

/// Something placed on a grid cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Item {
    /// A food source of the given kind.
    Food(FoodKind),
    /// A toxin, which blocks its own cell and repels agents around it.
    Toxin,
}

/// The agents' view of the world, borrowed while they move.
struct View<'a> {
    trail: &'a Field,
    repel: &'a Field,
    blocked: &'a [bool],
    occupied: &'a [Cell<bool>],
}

impl Terrain for View<'_> {
    fn scent(&self, x: f32, y: f32) -> Option<f32> {
        let pos = self.trail.cell_at(x, y)?;
        Some(self.trail.get(pos) - self.repel.get(pos))
    }

    fn try_enter(&self, from: (f32, f32), to: (f32, f32)) -> bool {
        let w = self.trail.width();
        let (Some(a), Some(b)) = (
            self.trail.cell_at(from.0, from.1),
            self.trail.cell_at(to.0, to.1),
        ) else {
            return false;
        };
        let (a, b) = (a.y * w + a.x, b.y * w + b.x);
        if a == b {
            return true;
        }
        if self.blocked[b] || self.occupied[b].get() {
            return false;
        }
        self.occupied[a].set(false);
        self.occupied[b].set(true);
        true
    }
}

/// A running slime mold simulation.
///
/// The world owns the pheromone trail, a toxin repellent field, the
/// agents and the placed items. Call [`World::step`] to advance it.
#[derive(Debug)]
pub struct World {
    params: SimParams,
    trail: Field,
    repel: Field,
    blocked: Vec<bool>,
    occupied: Vec<Cell<bool>>,
    scratch: Vec<f32>,
    landings: Vec<Pos>,
    agents: Vec<Agent>,
    items: Vec<(Pos, Item)>,
    rng: StdRng,
    tick: u64,
}

impl World {
    /// Creates an empty world. All randomness derives from `seed`.
    ///
    /// # Panics
    ///
    /// Panics if either dimension is zero.
    pub fn new(width: usize, height: usize, params: SimParams, seed: u64) -> Self {
        let mut world = World {
            params,
            trail: Field::new(width, height),
            repel: Field::new(width, height),
            blocked: vec![false; width * height],
            occupied: vec![Cell::new(false); width * height],
            scratch: Vec::with_capacity(width * height),
            landings: Vec::new(),
            agents: Vec::new(),
            items: Vec::new(),
            rng: StdRng::seed_from_u64(seed),
            tick: 0,
        };
        world.rebuild_repellent();
        world
    }

    /// Grid width in cells.
    pub fn width(&self) -> usize {
        self.trail.width()
    }

    /// Grid height in cells.
    pub fn height(&self) -> usize {
        self.trail.height()
    }

    /// Returns `true` if `pos` is on the grid.
    pub fn contains(&self, pos: Pos) -> bool {
        self.trail.contains(pos)
    }

    /// The pheromone trail field.
    pub fn trail(&self) -> &Field {
        &self.trail
    }

    /// Number of ticks simulated so far.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// The item at `pos`, if any.
    pub fn item_at(&self, pos: Pos) -> Option<Item> {
        self.items
            .iter()
            .find(|(p, _)| *p == pos)
            .map(|&(_, item)| item)
    }

    /// Returns `true` if agents cannot enter `pos` (it holds a toxin).
    ///
    /// # Panics
    ///
    /// Panics if `pos` is outside the grid.
    pub fn is_blocked(&self, pos: Pos) -> bool {
        assert!(self.contains(pos));
        self.blocked[pos.y * self.width() + pos.x]
    }

    /// Scatters `count` agents with random headings in a disk of `radius`
    /// cells around `center`, one per cell, avoiding blocked cells.
    ///
    /// This is the initial "spore drop" that the colony grows from. If the
    /// disk fills up, the remaining agents are not placed.
    pub fn spawn_colony(&mut self, center: Pos, count: usize, radius: f32) {
        self.mark_occupied();
        let w = self.width();
        let (cx, cy) = (center.x as f32 + 0.5, center.y as f32 + 0.5);
        for _ in 0..count {
            // A few attempts per agent; give up quietly if the area is full.
            for _ in 0..20 {
                let angle = self.rng.random_range(0.0..TAU);
                let dist = radius * self.rng.random::<f32>().sqrt();
                let (x, y) = (cx + angle.cos() * dist, cy + angle.sin() * dist);
                let Some(pos) = self.trail.cell_at(x, y) else {
                    continue;
                };
                let cell = &self.occupied[pos.y * w + pos.x];
                if !self.is_blocked(pos) && !cell.get() {
                    cell.set(true);
                    let heading = self.rng.random_range(0.0..TAU);
                    self.agents.push(Agent::new(x, y, heading));
                    break;
                }
            }
        }
    }

    /// Recomputes which cells hold an agent.
    fn mark_occupied(&mut self) {
        let w = self.width();
        self.occupied.iter().for_each(|c| c.set(false));
        for a in &self.agents {
            if let Some(pos) = self.trail.cell_at(a.x, a.y) {
                self.occupied[pos.y * w + pos.x].set(true);
            }
        }
    }

    /// Places `item` at `pos`.
    ///
    /// Returns `false` (and changes nothing) if `pos` is off the grid or
    /// already holds an item. Placing a toxin kills any agents standing
    /// on its cell.
    pub fn place(&mut self, pos: Pos, item: Item) -> bool {
        if !self.contains(pos) || self.item_at(pos).is_some() {
            return false;
        }
        self.items.push((pos, item));
        if item == Item::Toxin {
            self.rebuild_repellent();
        }
        true
    }

    /// Removes and returns the item at `pos`, if any.
    pub fn remove(&mut self, pos: Pos) -> Option<Item> {
        let index = self.items.iter().position(|(p, _)| *p == pos)?;
        let (_, item) = self.items.remove(index);
        if item == Item::Toxin {
            self.rebuild_repellent();
        }
        Some(item)
    }

    /// Recomputes the repellent field (map edges plus toxins) and the
    /// blocked mask, and removes agents standing on blocked cells.
    fn rebuild_repellent(&mut self) {
        let (w, h) = (self.width(), self.height());
        self.repel.fill(0.0);
        self.blocked.fill(false);

        // Without this, agents that bump into the edge slide along it and
        // reinforce the border into a highway.
        let band = self.params.edge_band;
        if band > 0 {
            for y in 0..h {
                for x in 0..w {
                    let d = x.min(y).min(w - 1 - x).min(h - 1 - y);
                    if d < band {
                        let falloff = 1.0 - d as f32 / band as f32;
                        self.repel
                            .add(Pos::new(x, y), self.params.edge_strength * falloff);
                    }
                }
            }
        }

        let r = self.params.toxin_radius;
        let strength = self.params.toxin_strength;
        for &(pos, item) in &self.items {
            if item != Item::Toxin {
                continue;
            }
            self.blocked[pos.y * w + pos.x] = true;
            for y in pos.y.saturating_sub(r)..=(pos.y + r).min(h - 1) {
                for x in pos.x.saturating_sub(r)..=(pos.x + r).min(w - 1) {
                    let dx = x as f32 - pos.x as f32;
                    let dy = y as f32 - pos.y as f32;
                    let falloff = 1.0 - (dx * dx + dy * dy).sqrt() / (r as f32 + 1.0);
                    if falloff > 0.0 {
                        self.repel.add(Pos::new(x, y), strength * falloff);
                    }
                }
            }
        }
        let trail = &self.trail;
        let blocked = &self.blocked;
        self.agents.retain(|a| {
            trail
                .cell_at(a.x, a.y)
                .is_some_and(|pos| !blocked[pos.y * w + pos.x])
        });
    }

    /// Advances the simulation by one tick.
    ///
    /// 1. Cities and lures emit pheromone into the cells around them.
    /// 2. Every agent senses, rotates and moves, in a fixed order, using the
    ///    same snapshot of the trail. An agent only moves into an empty
    ///    cell, which keeps trails from collapsing into one crowded highway.
    /// 3. Each agent deposits pheromone where it landed.
    /// 4. The trail diffuses and decays; toxin cells are wiped clean.
    pub fn step(&mut self) {
        let (w, h) = (self.width(), self.height());
        let r = self.params.food_radius;
        for &(pos, item) in &self.items {
            let strength = match item {
                Item::Food(FoodKind::City) => self.params.food_strength,
                Item::Food(FoodKind::Lure) => self.params.lure_strength,
                Item::Toxin => continue,
            };
            for y in pos.y.saturating_sub(r)..=(pos.y + r).min(h - 1) {
                for x in pos.x.saturating_sub(r)..=(pos.x + r).min(w - 1) {
                    self.trail.add(Pos::new(x, y), strength);
                }
            }
        }

        self.landings.clear();
        self.mark_occupied();
        let view = View {
            trail: &self.trail,
            repel: &self.repel,
            blocked: &self.blocked,
            occupied: &self.occupied,
        };
        for agent in &mut self.agents {
            if let Some(pos) = agent.step(&view, &self.params, &mut self.rng) {
                self.landings.push(pos);
            }
        }
        for &pos in &self.landings {
            self.trail.add(pos, self.params.deposit);
        }

        self.trail
            .diffuse_decay(&mut self.scratch, self.params.diffuse, self.params.decay);
        for (i, &b) in self.blocked.iter().enumerate() {
            if b {
                self.trail.set(Pos::new(i % w, i / w), 0.0);
            }
        }
        self.tick += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    // ---- Field ----

    #[test]
    fn get_set_add() {
        let mut f = Field::new(4, 3);
        assert_eq!(f.get(Pos::new(3, 2)), 0.0);
        f.set(Pos::new(3, 2), 2.0);
        f.add(Pos::new(3, 2), 0.5);
        assert_eq!(f.get(Pos::new(3, 2)), 2.5);
    }

    #[test]
    #[should_panic]
    fn get_out_of_bounds_panics() {
        Field::new(2, 2).get(Pos::new(2, 0));
    }

    #[test]
    fn points_map_to_cells_by_flooring() {
        let f = Field::new(3, 3);
        assert_eq!(f.cell_at(2.9, 1.0), Some(Pos::new(2, 1)));
        assert_eq!(f.cell_at(3.0, 1.0), None);
        assert_eq!(f.cell_at(-0.1, 1.0), None);
        assert_eq!(f.cell_at(f32::NAN, 1.0), None);
        assert_eq!(f.cell_at(0.5, 2.5), Some(Pos::new(0, 2)));
    }

    #[test]
    fn uniform_field_is_unchanged_by_diffusion() {
        let mut f = Field::new(5, 4);
        f.fill(3.0);
        let mut scratch = Vec::new();
        f.diffuse_decay(&mut scratch, 1.0, 0.0);
        assert!(f.values().iter().all(|&v| (v - 3.0).abs() < 1e-6));
    }

    #[test]
    fn decay_scales_values() {
        let mut f = Field::new(3, 3);
        f.fill(10.0);
        let mut scratch = Vec::new();
        f.diffuse_decay(&mut scratch, 0.0, 0.25);
        assert!(f.values().iter().all(|&v| (v - 7.5).abs() < 1e-5));
    }

    #[test]
    fn diffusion_spreads_a_spike() {
        let mut f = Field::new(5, 5);
        let center = Pos::new(2, 2);
        f.set(center, 9.0);
        let mut scratch = Vec::new();
        f.diffuse_decay(&mut scratch, 1.0, 0.0);
        // Full diffusion replaces each cell with its neighborhood mean.
        assert!((f.get(center) - 1.0).abs() < 1e-6);
        assert!((f.get(Pos::new(1, 1)) - 1.0).abs() < 1e-6);
        assert!((f.get(Pos::new(3, 2)) - 1.0).abs() < 1e-6);
        assert_eq!(f.get(Pos::new(0, 0)), 0.0);
    }

    #[test]
    fn diffusion_never_creates_mass_in_interior() {
        let mut f = Field::new(7, 7);
        f.set(Pos::new(3, 3), 5.0);
        let total = |f: &Field| f.values().iter().sum::<f32>();
        let before = total(&f);
        let mut scratch = Vec::new();
        f.diffuse_decay(&mut scratch, 0.5, 0.0);
        assert!((total(&f) - before).abs() < 1e-4);
    }

    // ---- Agents ----

    /// An open 20×20 plane whose scent is given by a closure.
    struct Plane<F: Fn(f32, f32) -> f32>(F);

    impl<F: Fn(f32, f32) -> f32> Terrain for Plane<F> {
        fn scent(&self, x: f32, y: f32) -> Option<f32> {
            ((0.0..20.0).contains(&x) && (0.0..20.0).contains(&y)).then(|| (self.0)(x, y))
        }
        fn try_enter(&self, _from: (f32, f32), to: (f32, f32)) -> bool {
            self.scent(to.0, to.1).is_some()
        }
    }

    fn calm() -> SimParams {
        SimParams {
            wander: 0.0,
            ..SimParams::default()
        }
    }

    #[test]
    fn keeps_heading_when_front_is_strongest() {
        // Scent increases to the right (+x), the agent faces right.
        let terrain = Plane(|x, _| x);
        let mut agent = Agent::new(5.0, 10.0, 0.0);
        let mut rng = StdRng::seed_from_u64(1);
        let cell = agent.step(&terrain, &calm(), &mut rng);
        assert_eq!(agent.heading, 0.0);
        assert_eq!(cell, Some(Pos::new(6, 10)));
    }

    #[test]
    fn turns_toward_stronger_side() {
        // Facing right; scent increases downward (+y), which is the
        // agent's right-hand side because y grows downward.
        let terrain = Plane(|_, y| y);
        let params = calm();
        let mut agent = Agent::new(10.0, 10.0, 0.0);
        let mut rng = StdRng::seed_from_u64(1);
        agent.step(&terrain, &params, &mut rng);
        assert!((agent.heading - params.turn_angle).abs() < 1e-6);

        // And upward means turning left.
        let terrain = Plane(|_, y| -y);
        let mut agent = Agent::new(10.0, 10.0, 0.0);
        agent.step(&terrain, &params, &mut rng);
        assert!((agent.heading - (TAU - params.turn_angle)).abs() < 1e-5);
    }

    #[test]
    fn turns_randomly_when_front_is_weakest() {
        // A valley along the agent's path: both sides smell better.
        let terrain = Plane(|_, y| (y - 10.0).abs());
        let params = calm();
        let mut rng = StdRng::seed_from_u64(5);
        let mut lefts = 0;
        let mut rights = 0;
        for _ in 0..50 {
            let mut agent = Agent::new(5.0, 10.0, 0.0);
            agent.step(&terrain, &params, &mut rng);
            if (agent.heading - params.turn_angle).abs() < 1e-5 {
                rights += 1;
            } else {
                lefts += 1;
            }
        }
        assert!(lefts > 0 && rights > 0);
    }

    #[test]
    fn bounces_off_the_edge() {
        let terrain = Plane(|_, _| 0.0);
        let mut agent = Agent::new(19.5, 10.0, 0.0);
        let mut rng = StdRng::seed_from_u64(9);
        let cell = agent.step(&terrain, &calm(), &mut rng);
        assert_eq!(cell, None);
        assert_eq!((agent.x, agent.y), (19.5, 10.0));
        assert!((0.0..TAU).contains(&agent.heading));
    }

    #[test]
    fn off_world_reads_as_no_scent() {
        let params = calm();
        let mut rng = StdRng::seed_from_u64(2);
        let up = 3.0 * FRAC_PI_2;

        // Facing up along the left edge on a uniformly scented plane: the
        // off-world left sensor smells nothing, so the agent turns right.
        let terrain = Plane(|_, _| 1.0);
        let mut agent = Agent::new(0.5, 10.0, up);
        agent.step(&terrain, &params, &mut rng);
        assert!((agent.heading - (up + params.turn_angle)).abs() < 1e-5);

        // On an unscented plane the edge is indistinguishable from empty
        // space, so the agent keeps going.
        let terrain = Plane(|_, _| 0.0);
        let mut agent = Agent::new(0.5, 10.0, up);
        agent.step(&terrain, &params, &mut rng);
        assert!((agent.heading - up).abs() < 1e-5);
    }

    // ---- World ----

    fn world() -> World {
        World::new(30, 20, SimParams::default(), 1)
    }

    #[test]
    fn spawn_places_agents_near_center() {
        let mut w = world();
        w.spawn_colony(Pos::new(15, 10), 10, 3.0);
        assert_eq!(w.agents.len(), 10);
        for a in &w.agents {
            assert!((a.x - 15.5).abs() <= 3.01 && (a.y - 10.5).abs() <= 3.01);
        }
    }

    /// The cells the agents stand in, sorted, with duplicates kept.
    fn agent_cells(w: &World) -> Vec<(usize, usize)> {
        let mut cells: Vec<_> = w
            .agents
            .iter()
            .map(|a| (a.x as usize, a.y as usize))
            .collect();
        cells.sort_unstable();
        cells
    }

    #[test]
    fn spawn_drops_agents_that_do_not_fit() {
        // A disk of radius 2 has only about 16 cells.
        let mut w = world();
        w.spawn_colony(Pos::new(15, 10), 100, 2.0);
        let mut cells = agent_cells(&w);
        assert!(w.agents.len() < 30, "{} agents", w.agents.len());
        cells.dedup();
        assert_eq!(cells.len(), w.agents.len(), "two agents share a cell");
    }

    #[test]
    fn at_most_one_agent_per_cell() {
        let mut w = world();
        w.spawn_colony(Pos::new(15, 10), 150, 8.0);
        w.place(Pos::new(10, 10), Item::Food(FoodKind::City));
        w.place(Pos::new(22, 8), Item::Food(FoodKind::City));
        for _ in 0..300 {
            w.step();
            let mut cells = agent_cells(&w);
            let n = cells.len();
            cells.dedup();
            assert_eq!(
                cells.len(),
                n,
                "two agents share a cell at tick {}",
                w.tick()
            );
        }
    }

    #[test]
    fn placing_and_removing_items() {
        let mut w = world();
        let p = Pos::new(4, 4);
        assert!(w.place(p, Item::Food(FoodKind::Lure)));
        assert!(!w.place(p, Item::Toxin), "cell already occupied");
        assert!(!w.place(Pos::new(30, 0), Item::Toxin), "off the grid");
        assert_eq!(w.item_at(p), Some(Item::Food(FoodKind::Lure)));
        assert_eq!(w.remove(p), Some(Item::Food(FoodKind::Lure)));
        assert_eq!(w.remove(p), None);
        assert_eq!(w.item_at(p), None);
    }

    #[test]
    fn toxin_blocks_its_cell_and_kills_agents_there() {
        let mut w = world();
        let p = Pos::new(10, 10);
        w.spawn_colony(p, 50, 0.4);
        assert!(!w.agents.is_empty());
        w.place(p, Item::Toxin);
        assert!(w.is_blocked(p));
        assert!(w.agents.is_empty());
        w.remove(p);
        assert!(!w.is_blocked(p));
    }

    #[test]
    fn food_emits_pheromone() {
        let mut w = world();
        let p = Pos::new(5, 5);
        w.place(p, Item::Food(FoodKind::City));
        w.step();
        assert!(w.trail().get(p) > 0.0);
        assert_eq!(w.trail().get(Pos::new(25, 15)), 0.0);
        assert_eq!(w.tick(), 1);
    }

    #[test]
    fn lures_emit_more_than_cities() {
        let mut w = world();
        let city = Pos::new(5, 5);
        let lure = Pos::new(20, 5);
        w.place(city, Item::Food(FoodKind::City));
        w.place(lure, Item::Food(FoodKind::Lure));
        w.step();
        assert!(w.trail().get(lure) > w.trail().get(city));
    }

    #[test]
    fn agents_deposit_trail() {
        let mut w = world();
        w.spawn_colony(Pos::new(15, 10), 100, 2.0);
        w.step();
        assert!(w.trail().values().iter().sum::<f32>() > 0.0);
    }

    #[test]
    fn toxin_cells_stay_clean_and_unvisited() {
        let mut w = world();
        let toxin = Pos::new(15, 10);
        w.place(toxin, Item::Toxin);
        w.spawn_colony(Pos::new(15, 6), 300, 3.0);
        for _ in 0..100 {
            w.step();
            assert_eq!(w.trail().get(toxin), 0.0);
            for a in &w.agents {
                assert_ne!(w.trail().cell_at(a.x, a.y), Some(toxin));
            }
        }
    }

    #[test]
    fn same_seed_is_deterministic() {
        let run = || {
            let mut w = world();
            w.spawn_colony(Pos::new(15, 10), 100, 3.0);
            for _ in 0..20 {
                w.step();
            }
            w.trail().clone()
        };
        assert_eq!(run(), run());
    }
}
