//! # slime_mold
//!
//! The simulation engine behind *Creep: Slime Mold Network Builder*.
//!
//! The engine is an agent-based model of the slime mold. Hundreds of
//! blind [`Agent`]s wander over a continuous plane
//! that is discretized into a pheromone [`Field`]. Every tick each agent:
//!
//! 1. **Senses** the field at three points ahead of it (front-left,
//!    front, front-right),
//! 2. **Rotates** toward the strongest reading,
//! 3. **Moves** one step forward and **deposits** pheromone where it lands.
//!
//! Afterwards the whole field **diffuses** (blurs) and **decays**. Food
//! sources continuously emit pheromone and toxins repel agents. No agent
//! knows anything about the map, yet trails that are used often get
//! reinforced while unused trails evaporate, so a transport network
//! linking the food sources emerges from purely local rules.
//!
//! The crate is organized in three layers:
//!
//! * This file: shared basics, i.e. grid positions ([`Pos`]) and the
//!   tunable model constants ([`SimParams`]).
//! * [`world`]: the simulation itself: the pheromone grid ([`Field`]),
//!   the sense / rotate / move rule ([`Agent`], [`Terrain`]) and the full
//!   simulation state and tick ([`World`]).
//! * [`game`]: measuring the emergent network ([`analyze`],
//!   [`NetworkReport`]) and the game rules on top of it ([`Game`]).
//!
//! Nothing in this crate does terminal I/O; rendering lives in the `creep`
//! binary.
//!
//! ```
//! use slime_mold::{Game, GameConfig};
//!
//! let config = GameConfig { width: 40, height: 20, agents: 300, ..GameConfig::default() };
//! let mut game = Game::new(config);
//! for _ in 0..50 {
//!     game.step();
//! }
//! assert_eq!(game.world().tick(), 50);
//! ```

#![warn(missing_docs)]

use std::f32::consts::PI;

pub mod game;
pub mod world;

pub use game::{Game, GameConfig, NetworkReport, PlaceError, RemoveError, Tool, analyze};
pub use world::{Agent, Field, FoodKind, Item, Terrain, World};

// ========================================================================
// Grid positions
// ========================================================================

/// An integer cell coordinate on the simulation grid.
///
/// `x` grows to the right and `y` grows downward, matching terminal
/// rows and columns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pos {
    /// Column index.
    pub x: usize,
    /// Row index.
    pub y: usize,
}

impl Pos {
    /// Creates a position from a column and a row.
    pub const fn new(x: usize, y: usize) -> Self {
        Pos { x, y }
    }

    /// Chebyshev ("king move") distance to `other`: the number of
    /// 8-connected steps needed to get there on an empty grid.
    pub fn chebyshev(self, other: Pos) -> usize {
        self.x.abs_diff(other.x).max(self.y.abs_diff(other.y))
    }
}

// ========================================================================
// Model parameters
// ========================================================================

/// Constants that control agent behavior and pheromone dynamics.
///
/// Distances are measured in grid cells and angles in radians. The
/// [`Default`] values were tuned by experiment to produce branching
/// networks on terminal-sized grids (roughly 80 by 40 cells)
#[derive(Debug, Clone)]
pub struct SimParams {
    /// Angle between an agent's front sensor and each side sensor.
    pub sensor_angle: f32,
    /// How far ahead of the agent its sensors sample the field.
    pub sensor_distance: f32,
    /// How far an agent rotates when it decides to turn.
    pub turn_angle: f32,
    /// Random heading noise added every tick, uniformly in
    /// `[-wander, wander]`. Breaks symmetry and lets the colony explore.
    pub wander: f32,
    /// Distance an agent moves each tick.
    pub step_size: f32,
    /// Pheromone an agent deposits in the cell it lands on.
    pub deposit: f32,
    /// Fraction (0 to 1) by which each cell moves toward the mean of its
    /// 3×3 neighborhood every tick.
    pub diffuse: f32,
    /// Fraction (0 to 1) of pheromone that evaporates every tick.
    pub decay: f32,
    /// Pheromone emitted per tick into each cell around a city.
    pub food_strength: f32,
    /// Pheromone emitted per tick into each cell around a player's food
    /// lure. Stronger than a city, so lures can pull the network.
    pub lure_strength: f32,
    /// Chebyshev radius of the square of cells a city or lure emits into.
    pub food_radius: usize,
    /// Repellent strength at the center of a toxin. It is subtracted from
    /// what agents sense and falls off linearly with distance.
    pub toxin_strength: f32,
    /// Radius (in cells) of a toxin's repellent area.
    pub toxin_radius: usize,
    /// Width (in cells) of the repellent band along the map edges.
    /// Zero disables it.
    pub edge_band: usize,
    /// Repellent strength on the outermost cells; it falls off linearly
    /// across the band.
    pub edge_strength: f32,
}

impl Default for SimParams {
    fn default() -> Self {
        SimParams {
            sensor_angle: PI / 8.0,
            sensor_distance: 5.0,
            turn_angle: PI / 4.0,
            wander: 0.05,
            step_size: 1.0,
            deposit: 5.0,
            diffuse: 0.1,
            decay: 0.2,
            food_strength: 2.0,
            lure_strength: 4.0,
            food_radius: 1,
            toxin_strength: 120.0,
            toxin_radius: 4,
            edge_band: 3,
            edge_strength: 5.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- Grid positions ----

    #[test]
    fn chebyshev_distance() {
        let a = Pos::new(2, 3);
        assert_eq!(a.chebyshev(a), 0);
        assert_eq!(a.chebyshev(Pos::new(5, 4)), 3);
        assert_eq!(Pos::new(5, 4).chebyshev(a), 3);
        assert_eq!(a.chebyshev(Pos::new(2, 10)), 7);
    }
}
