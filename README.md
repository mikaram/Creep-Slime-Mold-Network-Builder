# Creep-Slime-Mold-Network-Builder

**Author:** Michael Karam

## What it does

_Creep_ is a terminal simulation and puzzle game built on the pathfinding
behavior of the slime mold _Physarum polycephalum_. A few **cities** (`C`)
are scattered across the map and a colony of a few hundred blind
agents is dropped in the middle. Each agent follows four local rules:

1. **Sense:** sample the pheromone field at three points ahead of it
   (front-left, front, front-right).
2. **Rotate:** turn toward the strongest reading (or randomly if the front is
   the weakest).
3. **Move and deposit:** step forward and drop pheromone in the new cell.
   A cell holds at most one agent, so an agent whose way is blocked stays
   put and picks a new direction.
4. **Diffuse and decay:** each tick the whole field blurs slightly and
   evaporates.

Cities constantly emit pheromone. Trails that many agents use get
reinforced, unused trails evaporate, and the agents form a
web of "highways" between cities. No agent knows where the cities are or
what the network looks like. The agents communicate only by changing the
shared grid (_stigmergy_), so the network is an emergent property of the
whole system.

Left alone, the colony usually links only some of the cities. The game
starts paused so you can plan. You have a $50 budget to steer the
growth: **food lures** (`F`, $10) emit more scent than a city and attract
the mold, and **toxins** (`X`, $5) block their own cell and repel agents
around them. Press Space to release the spores. You can keep placing and
removing items while the colony grows. The game measures the network
continuously: how many cities are in the largest linked group, how direct
the routes are, and how many cells the network uses. You win once every
city has stayed connected for 100 consecutive ticks.

### How it works

- **Library `slime_mold`**: the simulation engine
  - `src/lib.rs`: shared basics. `Pos` (grid positions) and `SimParams`
    (all the tunable model constants).
  - `src/world.rs`: the simulation.
    - `Field`: a 2D `f32` grid with a 3×3 mean-filter diffusion and decay
      step that does not allocate.
    - `Agent`: the sense/rotate/move rule. Agents only see the world
      through a small `Terrain` trait, which keeps them "blind" and makes
      them easy to unit test with mock terrains.
    - `World`: owns the trail field, a repellent field (toxins plus a soft
      band along the map edges), the agents, and the placed items. Each
      tick, all agents sense the same trail snapshot, move one at a time
      (only into empty cells), and then deposit.
  - `src/game.rs`: the game layer.
    - `analyze()`: thresholds the trail into "network cells", then runs
      breadth-first searches over 8-connected network cells to find
      linked groups of cities and route lengths.
    - `Game`: city generation, budget, buying and removing items (half
      refund), scoring, and the stable-completion win rule. The network
      is judged on a running average of the trail (roughly the last 20
      ticks), so a link has to last to count.
- **Binary `creep`** (`src/bin/creep/`): the front end.
  - `main.rs`: command-line options (a `clap` derive struct), fitting the map
    to the terminal, and the full-screen loop (raw mode,
    alternate screen, synchronized updates, and terminal restore on exit
    or panic).
  - `ui.rs`: `App`, the interactive state and key handling, kept apart
    from the terminal so it can be unit tested. Also the rendering, which
    maps trail density to an ASCII ramp (` .:-=+*#%@`) and a green
    256-color palette and draws the frame with `crossterm`.

The dependencies are [`crossterm`](https://crates.io/crates/crossterm) for
the terminal, [`clap`](https://crates.io/crates/clap) for the command-line
options and [`rand`](https://crates.io/crates/rand) for random numbers. All
simulation randomness comes from `rand`'s `StdRng`, seeded from the game
seed, so every run is reproducible.

## Building and running

You need a stable Rust toolchain (developed with Rust 1.97, edition 2024).

```bash
git clone https://github.com/mikaram/Creep-Slime-Mold-Network-Builder.git
```

```bash
cargo run --release
```

The game fills the terminal. It needs at least 23 rows (20 for the map
plus 3 status lines) and refuses to start in a shorter terminal, because on
a very flat map the colony can only grow sideways. On a wide terminal the map is
capped at three times its height (pass `--width` to override). Each run
picks a random map. The status line shows its seed (for example
`Seed 482913`). To replay that exact map, pass the seed
back in:

```bash
cargo run --release -- --seed 482913
```

The same seed and the same grid size always give the same map, because all
randomness comes from a random number generator seeded with it. Without
`--width` and `--height` the grid size follows the terminal, so a
different window size gives a different map. Use `--release`.

### Controls

| Key                          | Action                                                       |
| ---------------------------- | ------------------------------------------------------------ |
| Arrow keys / `h` `j` `k` `l` | Move the cursor (`H` `J` `K` `L` move 5 cells)               |
| `f`                          | Buy a food lure at the cursor ($10)                          |
| `t`                          | Buy a toxin at the cursor ($5)                               |
| `x` / Delete / Backspace     | Remove a lure or toxin (refunds half)                        |
| Space                        | Start / pause / resume (the game starts paused for planning) |
| `n`                          | Advance one tick while paused                                |
| `+` / `-`                    | Double / halve the speed (1 to 16 ticks per frame)           |
| `r`                          | Restart the same map                                         |
| `q` / Esc / Ctrl-C           | Quit                                                         |

### Command-line options

Run `cargo run --release -- --help` to print this list:

```text
--seed <N>     Seed for the map and simulation [default: random each run;
               the seed in use is shown in the status line]
--agents <N>   Number of slime mold agents [default: 15% of grid cells]
--cities <N>   Number of cities to connect [default: 5]
--budget <N>   Starting budget in dollars [default: 50]
--width <N>    Grid width [default: terminal width, at most 3 times the
               height]
--height <N>   Grid height [default: fits the terminal]
-h, --help     Print help
-V, --version  Print version
```

### Developer commands

```bash
cargo test
```

```bash
cargo clippy --all-targets -- -D warnings
```

```bash
cargo fmt --check
```

```bash
cargo doc --no-deps --open
```

## Example

The same seed and grid size always give the same map and the same run,
so this example can be replayed exactly. Start seed 1 on an 80×30 grid
(the terminal needs at least 80 columns and 33 rows):

```bash
cargo run --release -- --seed 1 --width 80 --height 30
```

The game starts paused with five cities (`C`) and $50. Left alone, this
colony keeps losing its links and after 600 ticks has only three of the
five cities connected. Instead, move the cursor and press `f` to buy
three food lures ($10 each) at column 42, row 12; column 49, row 25; and
column 5, row 12 (the bottom line confirms each position, as in
`Placed ... at (42, 12)`). Then press space. The lures hold the routes to
the far cities in place, and a few seconds later the game announces the
win:

```text
..                                                                        .-. ..
-..                                                                      ..-. ..
--.                                                                     ..-.....
.=...                                                            .....  .=......
::........                                                     ...::........:..:
-=::...........                             ...               ..:+*+=--+==-:.::.
:+=--:::...........                        ..:..              ..:*C#*+=++==-:...
=-=--:---:.::::.....                       .-.:..             ..:**#+*==+--:....
..=-+*=++-==:-:::....       ................-.=:.            ..::+==+--=-::.....
...+=+-+-=.=.-=--::....  .....:...::..--.:::=+=..            .:.:=+-+::::::.
.::-=+*==......+==+::......:-+-*=+*:----*+-=++..             ..::=+++=--....
:=--###=-:=....++***-+-.::=+:+=:+=+---=+*###+=.               .-:+=*=....
=.:=#F#*:==...=*-#C#*++--=+=+:=::+++::=*+#F#=..              ..--++*:..
...=##%++-*:.:-:=***+=-+++++-+-*==-:-:-==###-..              .:===*-...
...=-**=+::=-=.::::::::=*--:=+=+==*-=-+=-==+-=.             ..:++++:.....
....:=**==:==..........+===::=++++-=+==:==---=..          ...-+--++::..+..
....:=+=--+:...       .......=-++-+--=::-==-+=:..      ....:-++-++-=+==.-..
-:..:++--:--.             ....=-==+*+:=::+==+==:..........+==+---=:=+*+--...
..:.:+=-::.:.               ..:--====+--=:==-*=:.....::-:-=+*++==---+==--....
..:.:+=-:::..                ..-+++==+--+:+--+----..:-=-***+=***=-=-++===....
.::::=+--...                  ..+***++--=--:*--=:==-+==+*C**+===::+==**+-....
....-++=::.                   ..:=++++==-==*++==--=--+--*##+:.....-=**#*+::..
....-=-+::.                    ..=+=*-=::+-++=*-++---+---=:.... ...:-#C#-:.....
....:-+-:..                     ..:+*--=:+++=*=**=*-=.......      ..:+**-:---=..
....-:=-..                       ..:++++-*+--+++###-.....          ..:==-::::::-
.=--==::.                         .:=*+-=+-==+==#F#-..              ..:-+--.....
....=-:..                         .:+**===+=----###:.                .--..-....
   ..+..                          .:*C*==:==...::-:..                .:...-..=..
    .:.                           .:++*=-+=.........                 .:...=...=.
    ...                           ..--++=-:...                       ..........:
Running x1 | Seed 1 | Tick 314 | Budget $20 | Cities 5/5 linked | Efficiency 100% | Network 422 cells | Won at tick 308
arrows/hjkl move | f food $10 | t toxin $5 | x remove | space pause | n step | +/- speed | r restart | q quit
Network complete at tick 308 with $20 left! Keep watching it optimize, or press r to replay.
```

This is a text copy of the screen; the game draws it in shades of green,
with cities, lures and the cursor highlighted, and animates it, so you
can watch the colony spread out from the center and settle into routes.
Denser characters mean stronger trails. The `#`/`%` patches around the
cities and lures are where the routes meet, the `+`/`*` bands are the
routes themselves, and the faint `.` and `:` haze is exploration that is
still evaporating. The routes form a real graph with several junctions,
not a set of separate paths. The win happens at tick 308 every time; the
tick shown on the status line depends on when you look.

## How it was tested

- **Unit tests written by Claude Opus 5.5 (58 in total, `cargo test`):**
  - `lib.rs`: grid distances.
  - `world.rs`, field: indexing, sampling and flooring, decay scaling, a spike
    spreading to its neighbors, uniform fields staying uniform, and mass
    conservation in the interior.
  - `world.rs`, agents: mock terrains check each branch of the rotation rule
    (straight ahead, turning toward the stronger side, random turns in a
    valley), bouncing off the edge, and off-world sensor readings.
  - `world.rs`, world: spawning (including dropping agents that do not
    fit), at most one agent per cell over 300 ticks, placing and removing
    items, toxins killing agents and staying free of trail, food emission
    (lures stronger than cities), deposits, and same-seed determinism.
  - `game.rs`, network: small hand-drawn grids for straight, diagonal, detour, gap,
    partial and largest-group cases, plus a regression test for groups
    double-counting cities.
  - `game.rs`, game: budget rules, refunds, protected cities, city spacing,
    termination of city placement on tiny maps, reset, and the
    stable-completion rule.
  - Binary: argument parsing, the game settings built from the options,
    fitting the grid to the terminal, the density ramp, line trimming,
    the status line, and the key handling of the interactive app
    (including starting paused).
  - A doctest on the crate front page.

  - **Parameter tuning:** This was done with going back and forth with Claude where
    I gave it a goal of tuning and it ran many tuning tests much faster than I could.
    When it would give me a set of parameters I would then try a few games myself with
    them and give it feedback until things felt right.

## What worked, what didn't, lessons learned

**Worked:**

- Performance was a non-issue: a tick on an 80×30 grid with a few hundred
  agents takes well under a millisecond in release mode. Which was a big
  worry of mine going in to the project.
- Seeded randomness: the same seed always gives the same map and the same
  run. That made bugs reproducible, let players replay a map with
  `--seed`, and made the README example exact.
- Starting the game paused, so the player can plan before the colony
  starts growing.

**Didn't work at first:**

- **Wall highways:** at first, sensors that pointed off the map read
  "negative infinity". Agents then slid along the walls and reinforced the
  border into a permanent highway. Reading off-map as "no scent" plus a soft
  repellent band along the edges mostly fixed it. Some trails still hug the
  edges near cities that sit close to a wall.
- **Winning without the player:** in playtesting on large terminal windows
  (which get more agents), the colony often linked every city on its own
  within a few seconds, before the player could do anything. Three changes
  fixed it: the game now starts paused for planning, cities emit
  less scent (2 instead of 3), and player lures emit more (4). In a sweep of
  20 maps at four terminal sizes, unaided wins in 600 ticks dropped from
  about half to 3 of 20, while lures can still win.
- **Collapse into one highway:** after a few thousand ticks the network
  slowly merged into a single thick band. Every agent could pile onto the
  strongest trail, which then got stronger still (in a long test run the
  brightest 5% of cells came to hold 68% of all pheromone). The fix is
  having at most one agent per cell. A crowded trail
  cannot absorb more agents, so the colony stays spread over several
  routes, and that share now stays flat around 30%. Retuning to fix this caused
  Toxins to stop working well: with the narrower sensor angle,
  agents sensed past a radius-3 toxin and squeezed by it. A toxin placed
  on the busiest trail cell left 53% of the trail right next to it,
  versus 2% before. Widening toxins to radius 4 (strength 120) brought
  that back down to 3%.
- **Flat terminals:** playtesting in a short VS Code terminal panel (about
  11 map rows by 155 columns) produced only horizontal lines. On a grid that
  short, the 3-row edge repellent bands top and bottom leave a thin corridor,
  and the colony can only spread sideways. The game now needs at least 20 map
  rows, caps the default width at three times the height, and cuts status
  lines to the terminal width.

**Lessons:**

- Emergent systems are chaotic. Moving a single lure a few cells can flip
  the result from "all connected" to "two groups". This makes the puzzle
  interesting but hard to balance.
- Playtest on real setups. The flat-terminal problem only showed up in a
  short VS Code terminal panel, and the too-easy wins only on large windows.
  Had I stuck to one sized window I would have never encountered either.

## Satisfaction and future work

I am happy with how it managed to turn out. There are some things I would
change if I had more time to work on it (better resolution perhaps)
however, the main thing I'd do with more time is try to get it
embedded into my website as a nice thing to show off.

## Contribution, sources and AI assistance

- **Idea and design:** the project idea, its rules, the food/toxin
  mechanic, the name and the proposal were developed in a conversation with
  **Google Gemini** (used for ideas, explanations and the proposal draft).
- **Implementation:** the UI terminal, unit tests, parameter tuning, this
  README and the doc comments were written with **Claude Opus 5.5** as well
  as various guidance with bugs saying what could be the cause.
- **Libraries:** [`crossterm`](https://crates.io/crates/crossterm) for
  terminal control, [`clap`](https://crates.io/crates/clap) for
  command-line parsing and [`rand`](https://crates.io/crates/rand) for
  random numbers.

## License

This project is dual-licensed under either of

- the MIT License ([LICENSE-MIT](LICENSE-MIT)), or
- the Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
