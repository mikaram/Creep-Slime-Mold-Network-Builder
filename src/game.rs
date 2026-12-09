//! Game rules on top of the simulation: measuring the emergent network,
//! cities, budget and winning.
//!
//! The agents never compute a network; it exists only as a pattern in
//! the pheromone trail. [`analyze`] measures it: cells whose trail value
//! reaches a threshold count as "network" cells, and breadth-first
//! searches over 8-connected network cells tell which cities are linked
//! to each other and how long the routes between them are.
//!
//! A [`Game`] scatters a few *cities* (fixed food sources) over the map
//! and drops a spore colony in the middle. The player spends a limited
//! budget on food lures and toxins to coax the slime mold into a network
//! that links every city. Because the colony's first chaotic burst can
//! touch everything briefly, the game is only won once the network has
//! stayed connected for [`GameConfig::stable_ticks`] consecutive ticks.

use std::collections::VecDeque;
use std::fmt;

use rand::{RngExt, SeedableRng, rngs::StdRng};

use crate::{Field, FoodKind, Item, Pos, SimParams, World};

// ========================================================================
// Network analysis
// ========================================================================

/// A summary of the network formed by strong trail cells.
#[derive(Debug, Clone, Copy, Default)]
pub struct NetworkReport {
    /// Number of target cells (cities) that should be connected.
    pub targets: usize,
    /// Size of the largest group of targets linked to each other through
    /// network cells. A lone target counts as a group of one; zero only if
    /// there are no targets.
    pub connected: usize,
    /// Total number of cells at or above the threshold anywhere on the
    /// grid, including disconnected fragments. A smaller network that
    /// still connects everything is a cheaper one.
    pub network_cells: usize,
    /// Route efficiency of the largest group, between 0 and 1: from the
    /// group's first target to each other member, the straight-line
    /// (Chebyshev) distance divided by the length of the shortest route
    /// through the network, averaged. 1.0 means perfectly straight
    /// routes. Zero if no two targets are linked.
    pub efficiency: f32,
}

impl NetworkReport {
    /// Returns `true` if there are at least two targets and all of them
    /// are linked by a single network.
    pub fn is_complete(&self) -> bool {
        self.targets >= 2 && self.connected == self.targets
    }
}

/// Analyzes `trail`, treating cells with value `>= threshold` as part of
/// the network. Target cells always count as network cells.
///
/// # Panics
///
/// Panics if any target lies outside the field.
pub fn analyze(trail: &Field, targets: &[Pos], threshold: f32) -> NetworkReport {
    let w = trail.width();
    let mut is_net: Vec<bool> = trail.values().iter().map(|&v| v >= threshold).collect();
    let network_cells = is_net.iter().filter(|&&b| b).count();
    for t in targets {
        assert!(trail.contains(*t), "target {t:?} outside field");
        is_net[t.y * w + t.x] = true;
    }

    let mut report = NetworkReport {
        targets: targets.len(),
        network_cells,
        ..NetworkReport::default()
    };

    // One breadth-first search per connected group, rooted at the group's
    // first target. `group` labels every reached cell with the index of
    // its group's root; `dist` holds its distance from that root.
    let mut dist = vec![usize::MAX; is_net.len()];
    let mut group = vec![usize::MAX; is_net.len()];
    for (i, &root) in targets.iter().enumerate() {
        if group[root.y * w + root.x] != usize::MAX {
            continue; // Already part of an earlier group.
        }
        flood(trail, &is_net, root, i, &mut dist, &mut group);
        let mut members = 1;
        let mut ratio_sum = 0.0;
        for &t in &targets[i + 1..] {
            let cell = t.y * w + t.x;
            if group[cell] != i || t == root {
                continue;
            }
            let d = dist[cell];
            members += 1;
            if d > 0 {
                ratio_sum += root.chebyshev(t) as f32 / d as f32;
            }
        }
        if members > report.connected {
            report.connected = members;
            report.efficiency = if members > 1 {
                ratio_sum / (members - 1) as f32
            } else {
                0.0
            };
        }
    }
    report
}

/// Breadth-first search from `root` over 8-connected network cells that
/// no earlier search reached, writing each reached cell's step count into
/// `dist` and `label` into `group`.
fn flood(
    trail: &Field,
    is_net: &[bool],
    root: Pos,
    label: usize,
    dist: &mut [usize],
    group: &mut [usize],
) {
    let (w, h) = (trail.width(), trail.height());
    let mut queue = VecDeque::new();
    dist[root.y * w + root.x] = 0;
    group[root.y * w + root.x] = label;
    queue.push_back(root);
    while let Some(p) = queue.pop_front() {
        let d = dist[p.y * w + p.x];
        for y in p.y.saturating_sub(1)..=(p.y + 1).min(h - 1) {
            for x in p.x.saturating_sub(1)..=(p.x + 1).min(w - 1) {
                let i = y * w + x;
                if is_net[i] && group[i] == usize::MAX {
                    dist[i] = d + 1;
                    group[i] = label;
                    queue.push_back(Pos::new(x, y));
                }
            }
        }
    }
}

// ========================================================================
// Game rules
// ========================================================================

/// Settings for a new [`Game`].
#[derive(Debug, Clone)]
pub struct GameConfig {
    /// Grid width in cells.
    pub width: usize,
    /// Grid height in cells.
    pub height: usize,
    /// Seed for city placement and the simulation.
    pub seed: u64,
    /// Number of agents in the starting colony.
    pub agents: usize,
    /// Number of cities to connect.
    pub cities: usize,
    /// Starting budget, in dollars.
    pub budget: u32,
    /// Cost of a food lure.
    pub food_cost: u32,
    /// Cost of a toxin.
    pub toxin_cost: u32,
    /// Trail value at which a cell counts as part of the network.
    pub network_threshold: f32,
    /// How many consecutive ticks every city must stay connected before
    /// the network counts as complete.
    pub stable_ticks: u64,
    /// Model constants for the simulation.
    pub params: SimParams,
}

impl Default for GameConfig {
    fn default() -> Self {
        GameConfig {
            width: 80,
            height: 30,
            seed: 1,
            agents: 360,
            cities: 5,
            budget: 50,
            food_cost: 10,
            toxin_cost: 5,
            network_threshold: 3.8,
            stable_ticks: 100,
            params: SimParams::default(),
        }
    }
}

/// A tool the player can spend budget on.
#[derive(Debug, Clone, Copy)]
pub enum Tool {
    /// A food lure, which attracts the slime mold.
    Food,
    /// A toxin, which repels it.
    Toxin,
}

impl Tool {
    fn item(self) -> Item {
        match self {
            Tool::Food => Item::Food(FoodKind::Lure),
            Tool::Toxin => Item::Toxin,
        }
    }
}

impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Tool::Food => "food",
            Tool::Toxin => "toxin",
        })
    }
}

/// Why a [`Game::place`] call failed.
#[derive(Debug, PartialEq)]
pub enum PlaceError {
    /// The position is outside the grid.
    OutOfBounds,
    /// Something is already on that cell.
    Occupied,
    /// The budget cannot cover the cost.
    InsufficientFunds {
        /// What the tool costs.
        cost: u32,
        /// What the player has.
        budget: u32,
    },
}

impl fmt::Display for PlaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlaceError::OutOfBounds => f.write_str("that spot is off the map"),
            PlaceError::Occupied => f.write_str("that cell is already occupied"),
            PlaceError::InsufficientFunds { cost, budget } => {
                write!(f, "not enough budget: costs ${cost}, you have ${budget}")
            }
        }
    }
}

impl std::error::Error for PlaceError {}

/// Why a [`Game::remove`] call failed.
#[derive(Debug, PartialEq)]
pub enum RemoveError {
    /// There is nothing on that cell.
    Empty,
    /// Cities are part of the map and cannot be removed.
    City,
}

impl fmt::Display for RemoveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RemoveError::Empty => "there is nothing to remove there",
            RemoveError::City => "cities cannot be removed",
        })
    }
}

impl std::error::Error for RemoveError {}

/// How far the smoothed trail moves toward the live trail each tick.
/// 0.05 averages over roughly the last 20 ticks.
const SMOOTHING: f32 = 0.05;

/// A game in progress.
#[derive(Debug)]
pub struct Game {
    config: GameConfig,
    world: World,
    /// A running average of the trail. The network is judged on this, so
    /// a link must last, not just flicker into existence for one tick.
    smoothed: Field,
    cities: Vec<Pos>,
    budget: u32,
    report: NetworkReport,
    streak: u64,
    completed_at: Option<u64>,
}

impl Game {
    /// Starts a new game: places the cities, then drops the spore colony
    /// in the center of the map.
    ///
    /// # Panics
    ///
    /// Panics if the configured grid has a zero dimension.
    pub fn new(config: GameConfig) -> Self {
        let mut world = World::new(
            config.width,
            config.height,
            config.params.clone(),
            config.seed,
        );
        let center = Pos::new(config.width / 2, config.height / 2);
        // The map gets its own generator, seeded differently from the
        // world's, so city placement and agent movement draw independent
        // random numbers from the same game seed.
        let mut rng = StdRng::seed_from_u64(config.seed.wrapping_mul(0x2545_F491_4F6C_DD1D));
        let cities = generate_cities(config.width, config.height, config.cities, center, &mut rng);
        for &c in &cities {
            world.place(c, Item::Food(FoodKind::City));
        }
        // One agent per cell: make the starting disk about twice as large
        // as the colony, so every agent finds a free cell.
        let radius = (2.0 * config.agents as f32 / std::f32::consts::PI)
            .sqrt()
            .max(1.0);
        world.spawn_colony(center, config.agents, radius);
        let report = analyze(world.trail(), &cities, config.network_threshold);
        Game {
            budget: config.budget,
            smoothed: Field::new(config.width, config.height),
            config,
            world,
            cities,
            report,
            streak: 0,
            completed_at: None,
        }
    }

    /// Starts the same game over from scratch.
    pub fn reset(&mut self) {
        *self = Game::new(self.config.clone());
    }

    /// The configuration this game was created with.
    pub fn config(&self) -> &GameConfig {
        &self.config
    }

    /// The underlying simulation.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// Money left to spend.
    pub fn budget(&self) -> u32 {
        self.budget
    }

    /// The network analysis as of the latest tick, judged on the trail
    /// averaged over roughly the last 20 ticks.
    pub fn report(&self) -> NetworkReport {
        self.report
    }

    /// The tick on which the network first counted as complete (every
    /// city connected for [`GameConfig::stable_ticks`] ticks in a row), if
    /// that has happened.
    pub fn completed_at(&self) -> Option<u64> {
        self.completed_at
    }

    /// What `tool` costs.
    pub fn cost(&self, tool: Tool) -> u32 {
        match tool {
            Tool::Food => self.config.food_cost,
            Tool::Toxin => self.config.toxin_cost,
        }
    }

    /// Buys `tool` and places it at `pos`.
    pub fn place(&mut self, tool: Tool, pos: Pos) -> Result<(), PlaceError> {
        if !self.world.contains(pos) {
            return Err(PlaceError::OutOfBounds);
        }
        if self.world.item_at(pos).is_some() {
            return Err(PlaceError::Occupied);
        }
        let cost = self.cost(tool);
        if cost > self.budget {
            return Err(PlaceError::InsufficientFunds {
                cost,
                budget: self.budget,
            });
        }
        let placed = self.world.place(pos, tool.item());
        debug_assert!(placed, "checked above");
        self.budget -= cost;
        Ok(())
    }

    /// Removes the lure or toxin at `pos`, refunding half its cost.
    /// Returns the refund.
    pub fn remove(&mut self, pos: Pos) -> Result<u32, RemoveError> {
        let tool = match self.world.item_at(pos) {
            None => return Err(RemoveError::Empty),
            Some(Item::Food(FoodKind::City)) => return Err(RemoveError::City),
            Some(Item::Food(FoodKind::Lure)) => Tool::Food,
            Some(Item::Toxin) => Tool::Toxin,
        };
        self.world.remove(pos);
        let refund = self.cost(tool) / 2;
        self.budget += refund;
        Ok(refund)
    }

    /// Advances the simulation one tick and re-scores the network.
    pub fn step(&mut self) {
        self.world.step();
        let trail = self.world.trail();
        for y in 0..trail.height() {
            for x in 0..trail.width() {
                let pos = Pos::new(x, y);
                let s = self.smoothed.get(pos);
                self.smoothed.set(pos, s + SMOOTHING * (trail.get(pos) - s));
            }
        }
        self.report = analyze(&self.smoothed, &self.cities, self.config.network_threshold);
        self.streak = if self.report.is_complete() {
            self.streak + 1
        } else {
            0
        };
        if self.completed_at.is_none() && self.streak >= self.config.stable_ticks {
            self.completed_at = Some(self.world.tick());
        }
    }
}

/// Picks `count` city positions, keeping them away from the edges, the
/// colony at `center`, and each other.
///
/// The required spacing starts at a third of the smaller dimension and
/// shrinks whenever random attempts keep failing, so this always
/// terminates. On tiny maps cities may end up close together, and if the
/// map has too few cells, fewer than `count` cities are returned.
fn generate_cities(
    width: usize,
    height: usize,
    count: usize,
    center: Pos,
    rng: &mut StdRng,
) -> Vec<Pos> {
    let margin = 2.min(width / 4).min(height / 4);
    let mut spacing = width.min(height) / 3;
    let mut cities: Vec<Pos> = Vec::with_capacity(count);
    let mut failures = 0;
    while cities.len() < count {
        let x = margin + rng.random_range(0..width - 2 * margin);
        let y = margin + rng.random_range(0..height - 2 * margin);
        let p = Pos::new(x, y);
        let ok = p.chebyshev(center) >= spacing
            && cities.iter().all(|&c| c.chebyshev(p) >= spacing.max(1));
        if ok {
            cities.push(p);
            failures = 0;
        } else {
            failures += 1;
            if failures > 200 {
                if spacing == 0 {
                    // No free cell left: return the cities placed so far.
                    break;
                }
                spacing -= 1;
                failures = 0;
            }
        }
    }
    cities
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- Network analysis ----

    /// Builds a field from rows of text where `#` is a strong cell.
    fn field(rows: &[&str]) -> Field {
        let mut f = Field::new(rows[0].len(), rows.len());
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                if c == '#' {
                    f.set(Pos::new(x, y), 10.0);
                }
            }
        }
        f
    }

    #[test]
    fn no_targets() {
        let f = field(&["##..", "...."]);
        let r = analyze(&f, &[], 1.0);
        assert_eq!(r.targets, 0);
        assert_eq!(r.connected, 0);
        assert_eq!(r.network_cells, 2);
        assert!(!r.is_complete());
    }

    #[test]
    fn straight_route_is_fully_efficient() {
        let f = field(&["......", "######", "......"]);
        let r = analyze(&f, &[Pos::new(0, 1), Pos::new(5, 1)], 1.0);
        assert_eq!(r.connected, 2);
        assert!(r.is_complete());
        assert!((r.efficiency - 1.0).abs() < 1e-6);
    }

    #[test]
    fn diagonal_links_count() {
        let f = field(&["#...", ".#..", "..#.", "...#"]);
        let r = analyze(&f, &[Pos::new(0, 0), Pos::new(3, 3)], 1.0);
        assert!(r.is_complete());
        assert!((r.efficiency - 1.0).abs() < 1e-6);
    }

    #[test]
    fn detour_lowers_efficiency() {
        let f = field(&["#....#", "#....#", "######"]);
        let r = analyze(&f, &[Pos::new(0, 0), Pos::new(5, 0)], 1.0);
        assert!(r.is_complete());
        // Straight-line distance 5; the U-shaped route takes 7 steps
        // (down, diagonal, three across, diagonal, up).
        assert!((r.efficiency - 5.0 / 7.0).abs() < 1e-6, "{}", r.efficiency);
    }

    #[test]
    fn gap_disconnects() {
        let f = field(&["###.###"]);
        let r = analyze(&f, &[Pos::new(0, 0), Pos::new(6, 0)], 1.0);
        assert_eq!(r.connected, 1);
        assert!(!r.is_complete());
        assert_eq!(r.efficiency, 0.0);
    }

    #[test]
    fn partial_connection_of_three() {
        let f = field(&["####...#"]);
        let r = analyze(&f, &[Pos::new(0, 0), Pos::new(3, 0), Pos::new(7, 0)], 1.0);
        assert_eq!(r.targets, 3);
        assert_eq!(r.connected, 2);
        assert!(!r.is_complete());
    }

    #[test]
    fn largest_group_wins_even_without_first_target() {
        let f = field(&["#..####"]);
        let r = analyze(&f, &[Pos::new(0, 0), Pos::new(3, 0), Pos::new(6, 0)], 1.0);
        assert_eq!(r.connected, 2);
        assert!((r.efficiency - 1.0).abs() < 1e-6);
    }

    #[test]
    fn later_groups_do_not_count_earlier_members() {
        // Targets 0 and 2 form one group; 1 and 3 another. The second
        // group must not also count target 2 from the first.
        let f = field(&["###....", ".......", "....###", "......."]);
        let targets = [
            Pos::new(0, 0),
            Pos::new(4, 2),
            Pos::new(2, 0),
            Pos::new(6, 2),
        ];
        let r = analyze(&f, &targets, 1.0);
        assert_eq!(r.connected, 2);
        assert!(r.efficiency <= 1.0, "efficiency {}", r.efficiency);
    }

    #[test]
    fn lone_targets_form_groups_of_one() {
        let f = field(&["......"]);
        let r = analyze(&f, &[Pos::new(0, 0), Pos::new(5, 0)], 1.0);
        assert_eq!(r.connected, 1);
        assert_eq!(r.efficiency, 0.0);
    }

    #[test]
    fn targets_count_even_below_threshold() {
        // Targets sit on weak cells but are adjacent to the route.
        let f = field(&[".##."]);
        let r = analyze(&f, &[Pos::new(0, 0), Pos::new(3, 0)], 1.0);
        assert!(r.is_complete());
    }

    // ---- Game rules ----

    fn small() -> GameConfig {
        GameConfig {
            width: 40,
            height: 20,
            agents: 300,
            ..GameConfig::default()
        }
    }

    #[test]
    fn new_game_places_cities_and_colony() {
        let g = Game::new(small());
        assert_eq!(g.cities.len(), 5);
        assert_eq!(g.budget(), 50);
        for &c in &g.cities {
            assert_eq!(g.world().item_at(c), Some(Item::Food(FoodKind::City)));
        }
        assert_eq!(g.report().targets, 5);
    }

    #[test]
    fn cities_are_spread_out() {
        let g = Game::new(small());
        let center = Pos::new(20, 10);
        let c = &g.cities;
        for (i, a) in c.iter().enumerate() {
            assert!(a.chebyshev(center) >= 6, "{a:?} too close to center");
            for b in &c[i + 1..] {
                assert!(a.chebyshev(*b) >= 6, "{a:?} and {b:?} too close");
            }
        }
    }

    #[test]
    fn city_generation_terminates_on_tiny_maps() {
        let mut rng = StdRng::seed_from_u64(3);
        let cities = generate_cities(4, 4, 10, Pos::new(2, 2), &mut rng);
        assert!(!cities.is_empty() && cities.len() < 10);
        for (i, a) in cities.iter().enumerate() {
            assert!(!cities[i + 1..].contains(a), "duplicate city {a:?}");
        }
    }

    #[test]
    fn placing_costs_money() {
        let mut g = Game::new(small());
        let spot = (0..40)
            .map(|x| Pos::new(x, 0))
            .find(|&p| g.world().item_at(p).is_none())
            .unwrap();
        g.place(Tool::Food, spot).unwrap();
        assert_eq!(g.budget(), 40);
        assert_eq!(g.place(Tool::Toxin, spot), Err(PlaceError::Occupied));
        assert_eq!(
            g.place(Tool::Toxin, Pos::new(40, 0)),
            Err(PlaceError::OutOfBounds)
        );
        assert_eq!(g.budget(), 40);
    }

    #[test]
    fn cannot_overspend() {
        let mut g = Game::new(GameConfig {
            budget: 7,
            ..small()
        });
        let free: Vec<Pos> = (0..40)
            .map(|x| Pos::new(x, 19))
            .filter(|&p| g.world().item_at(p).is_none())
            .collect();
        assert_eq!(
            g.place(Tool::Food, free[0]),
            Err(PlaceError::InsufficientFunds {
                cost: 10,
                budget: 7
            })
        );
        g.place(Tool::Toxin, free[0]).unwrap();
        assert_eq!(g.budget(), 2);
        assert!(g.place(Tool::Toxin, free[1]).is_err());
    }

    #[test]
    fn removing_refunds_half_and_protects_cities() {
        let mut g = Game::new(small());
        let city = g.cities[0];
        assert_eq!(g.remove(city), Err(RemoveError::City));
        let spot = (0..40)
            .map(|x| Pos::new(x, 0))
            .find(|&p| g.world().item_at(p).is_none())
            .unwrap();
        assert_eq!(g.remove(spot), Err(RemoveError::Empty));
        g.place(Tool::Food, spot).unwrap();
        assert_eq!(g.remove(spot), Ok(5));
        assert_eq!(g.budget(), 45);
    }

    #[test]
    fn reset_restores_initial_state() {
        let mut g = Game::new(small());
        let spot = (0..40)
            .map(|x| Pos::new(x, 0))
            .find(|&p| g.world().item_at(p).is_none())
            .unwrap();
        g.place(Tool::Toxin, spot).unwrap();
        g.step();
        g.reset();
        assert_eq!(g.budget(), 50);
        assert_eq!(g.world().tick(), 0);
        assert_eq!(g.world().item_at(spot), None);
    }

    #[test]
    fn completion_tick_is_recorded_once() {
        // On a tiny map the cities' own food plumes merge into a network.
        let mut g = Game::new(GameConfig {
            width: 6,
            height: 6,
            cities: 2,
            agents: 0,
            stable_ticks: 10,
            ..GameConfig::default()
        });
        let mut first_connected = None;
        for _ in 0..50 {
            g.step();
            if g.report().is_complete() && first_connected.is_none() {
                first_connected = Some(g.world().tick());
            }
        }
        let first_connected = first_connected.expect("plumes should merge");
        let done = g.completed_at().expect("completion recorded");
        assert_eq!(
            done,
            first_connected + 9,
            "needs 10 connected ticks in a row"
        );
        g.step();
        assert_eq!(g.completed_at(), Some(done));
    }
}
