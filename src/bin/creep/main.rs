//! `creep`: the terminal front end for *Creep: Slime Mold Network Builder*.
//!
//! Runs the [`slime_mold`] simulation in a full-screen crossterm UI.
//! This file holds start-up, the command-line options (parsed by `clap`)
//! and the terminal loop; the [`ui`] module holds the interactive state
//! and drawing.

mod ui;

use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::Parser;
use crossterm::{
    cursor::{Hide, Show},
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{
        self, BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen,
        LeaveAlternateScreen,
    },
};
use slime_mold::{Game, GameConfig};

use ui::App;

/// Time between frames in the interactive UI.
const FRAME: Duration = Duration::from_millis(50);

/// Terminal rows reserved below the grid for status and help.
const STATUS_ROWS: u16 = 3;

fn main() -> ExitCode {
    // On bad arguments or --help, clap prints a message and exits.
    let opts = Options::parse();
    match run(opts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("creep: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Puts the terminal into full-screen raw mode and restores it when
/// dropped, including when the program panics.
struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            default_hook(info);
        }));
        terminal::enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen, Hide)?;
        Ok(TerminalGuard)
    }
}

fn restore_terminal() {
    // Best effort: there is nothing useful to do if restoring fails.
    let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
    let _ = terminal::disable_raw_mode();
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn run(opts: Options) -> Result<(), String> {
    let (cols, rows) = terminal::size().map_err(|e| format!("cannot read terminal size: {e}"))?;
    if cols < 20 {
        return Err("the terminal is too narrow (need at least 20 columns)".into());
    }
    let size = opts.fit_terminal(cols as usize, rows.saturating_sub(STATUS_ROWS) as usize)?;
    // Without --seed, pick a new map each run. The seed is kept below one
    // million so it is easy to read off the status line and type back in.
    let seed = opts
        .seed
        .unwrap_or_else(|| rand::random_range(0..1_000_000));

    let mut app = App::new(Game::new(opts.game_config(size, seed)));
    app.screen_width = cols as usize;
    let _guard = TerminalGuard::enter().map_err(|e| e.to_string())?;
    game_loop(&mut app).map_err(|e| e.to_string())
}

fn game_loop(app: &mut App) -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout());
    loop {
        let frame_start = Instant::now();
        execute!(out, BeginSynchronizedUpdate)?;
        ui::draw(&mut out, app)?;
        execute!(out, EndSynchronizedUpdate)?;
        out.flush()?;

        // Handle input until it is time for the next frame.
        while let Some(remaining) = FRAME.checked_sub(frame_start.elapsed()) {
            if !event::poll(remaining)? {
                break;
            }
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    let ctrl_c = key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL);
                    if ctrl_c || matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) {
                        return Ok(());
                    }
                    app.handle_key(key.code);
                }
                Event::Resize(..) => execute!(out, terminal::Clear(terminal::ClearType::All))?,
                _ => {}
            }
        }
        app.update();
    }
}

// ========================================================================
// Command-line options
// ========================================================================

/// Smallest default grid height for the interactive game. On shorter
/// grids the edge repellent bands leave the colony only a thin corridor,
/// so it grows into flat horizontal lines instead of a network.
const MIN_HEIGHT: usize = 20;

/// Widest default grid relative to its height. Terminal cells are about
/// twice as tall as they are wide, so 3:1 in cells looks about 3:2.
const MAX_ASPECT: usize = 3;

/// Command-line options. `clap` builds the parser and the `--help` text
/// from the field types and doc comments below.
#[derive(Parser)]
#[command(
    name = "creep",
    version,
    about = "Grow a slime mold network that connects every city"
)]
struct Options {
    /// Seed for the map and simulation [default: random each run; the
    /// seed in use is shown in the status line]
    #[arg(long, value_name = "N")]
    seed: Option<u64>,

    /// Number of slime mold agents [default: 15% of grid cells]
    #[arg(long, value_name = "N")]
    agents: Option<usize>,

    /// Number of cities to connect
    #[arg(long, value_name = "N", default_value_t = GameConfig::default().cities)]
    cities: usize,

    /// Starting budget in dollars
    #[arg(long, value_name = "N", default_value_t = GameConfig::default().budget)]
    budget: u32,

    /// Grid width [default: terminal width, at most 3 times the height]
    #[arg(long, value_name = "N", value_parser = at_least_one)]
    width: Option<usize>,

    /// Grid height [default: fits the terminal]
    #[arg(long, value_name = "N", value_parser = at_least_one)]
    height: Option<usize>,
}

/// Parses a grid dimension, which must be a whole number of at least 1.
fn at_least_one(s: &str) -> Result<usize, String> {
    match s.parse() {
        Ok(0) => Err("must be at least 1".into()),
        Ok(n) => Ok(n),
        Err(_) => Err(format!("'{s}' is not a whole number")),
    }
}

impl Options {
    /// The grid size that fits a terminal area of `cols × rows` cells
    /// (rows already exclude the status lines). `--width` and `--height`
    /// are used if given, but never exceed the terminal.
    ///
    /// Without `--width`, the width is capped at [`MAX_ASPECT`] times the
    /// height. Fails if the resulting height is below [`MIN_HEIGHT`],
    /// unless a smaller `--height` was asked for explicitly.
    fn fit_terminal(&self, cols: usize, rows: usize) -> Result<(usize, usize), String> {
        let height = self.height.unwrap_or(rows).min(rows);
        if height < MIN_HEIGHT && self.height.is_none() {
            return Err(format!(
                "the terminal is too short: the map gets {rows} rows but needs at least \
                 {MIN_HEIGHT}. Make the terminal taller and run again."
            ));
        }
        let width = self.width.unwrap_or(height * MAX_ASPECT).min(cols);
        Ok((width, height))
    }

    /// The game settings for a grid of the given size and seed. Without
    /// `--agents`, the agent count scales with the grid area.
    fn game_config(&self, (width, height): (usize, usize), seed: u64) -> GameConfig {
        GameConfig {
            width,
            height,
            seed,
            agents: self.agents.unwrap_or(width * height * 3 / 20),
            cities: self.cities,
            budget: self.budget,
            ..GameConfig::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(s: &str) -> Result<Options, clap::Error> {
        Options::try_parse_from(std::iter::once("creep").chain(s.split_whitespace()))
    }

    #[test]
    fn clap_definition_is_valid() {
        Options::command().debug_assert();
    }

    #[test]
    fn defaults() {
        let o = parse("").unwrap();
        assert_eq!((o.seed, o.agents), (None, None));
        assert_eq!((o.width, o.height), (None, None));
        assert_eq!(o.cities, GameConfig::default().cities);
        assert_eq!(o.budget, GameConfig::default().budget);
    }

    #[test]
    fn all_options() {
        let o = parse("--seed 9 --agents 100 --cities 4 --budget 20 --width 60 --height 25");
        let o = o.unwrap();
        assert_eq!(o.seed, Some(9));
        assert_eq!((o.width, o.height), (Some(60), Some(25)));

        let config = o.game_config((60, 25), 9);
        assert_eq!((config.width, config.height, config.seed), (60, 25, 9));
        assert_eq!((config.agents, config.cities, config.budget), (100, 4, 20));
    }

    #[test]
    fn errors() {
        for bad in ["--seed", "--seed abc", "--width 0", "--height x", "--bogus"] {
            assert!(parse(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn agents_scale_with_area() {
        let o = parse("").unwrap();
        assert_eq!(o.game_config((100, 30), 1).agents, 100 * 30 * 3 / 20);
    }

    #[test]
    fn short_terminal_is_rejected() {
        let err = parse("").unwrap().fit_terminal(155, 10).unwrap_err();
        assert!(err.contains("too short"), "{err}");

        // An explicit small height is the player's choice.
        let o = parse("--height 12").unwrap();
        assert_eq!(o.fit_terminal(155, 30), Ok((36, 12)));
    }

    #[test]
    fn wide_terminal_is_capped() {
        assert_eq!(parse("").unwrap().fit_terminal(250, 30), Ok((90, 30)));
        // Narrow terminals keep their full width.
        assert_eq!(parse("").unwrap().fit_terminal(80, 30), Ok((80, 30)));
        // An explicit width may use the whole terminal, but no more.
        let o = parse("--width 200").unwrap();
        assert_eq!(o.fit_terminal(250, 30), Ok((200, 30)));
        let o = parse("--width 500 --height 90").unwrap();
        assert_eq!(o.fit_terminal(250, 30), Ok((250, 30)));
    }
}
