//! The interactive front end: game state and keyboard handling
//! ([`App`], kept independent of the terminal so it can be unit tested)
//! and turning the simulation into characters and colors.
//!
//! Trail density maps to a ramp of increasingly heavy ASCII characters
//! and, in the interactive UI, to increasingly bright shades of green.
//! The mapping is a saturating curve `v / (v + HALF)`, so faint trails
//! stay visible while dense highways do not wash out everything else.

use std::io::{self, Write};

use crossterm::{
    cursor::MoveTo,
    event::KeyCode,
    queue,
    style::{
        Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor,
    },
    terminal::{Clear, ClearType},
};
use slime_mold::{FoodKind, Game, Item, Pos, Tool};

// ========================================================================
// Interactive state and keys
// ========================================================================

/// Fastest allowed simulation speed, in ticks per frame.
pub const MAX_SPEED: u32 = 16;

/// The interactive session: the game plus UI state.
pub struct App {
    /// The game being played.
    pub game: Game,
    /// The cell the player is pointing at.
    pub cursor: Pos,
    /// Whether the simulation is paused.
    pub paused: bool,
    /// Ticks simulated per frame.
    pub speed: u32,
    /// Feedback line shown under the controls.
    pub message: String,
    /// Width of the terminal in columns. Status lines are cut to fit it,
    /// because a line that wraps past the bottom row scrolls the screen.
    pub screen_width: usize,
    announced_completion: bool,
}

impl App {
    /// Wraps `game`, with the cursor in the middle of the map.
    pub fn new(game: Game) -> Self {
        let cursor = Pos::new(game.world().width() / 2, game.world().height() / 2);
        let screen_width = game.world().width();
        App {
            game,
            cursor,
            paused: true,
            speed: 1,
            message: "Plan first: link every city (C). Place food (f) to lure the mold, toxins (t) to repel it. Press space to release the spores."
                .into(),
            screen_width,
            announced_completion: false,
        }
    }

    fn move_cursor(&mut self, dx: isize, dy: isize) {
        let (w, h) = (self.game.world().width(), self.game.world().height());
        let clamp = |v: usize, d: isize, max: usize| v.saturating_add_signed(d).min(max - 1);
        self.cursor = Pos::new(clamp(self.cursor.x, dx, w), clamp(self.cursor.y, dy, h));
    }

    fn place(&mut self, tool: Tool) {
        self.message = match self.game.place(tool, self.cursor) {
            Ok(()) => format!(
                "Placed {tool} at ({}, {}) for ${}.",
                self.cursor.x,
                self.cursor.y,
                self.game.cost(tool)
            ),
            Err(e) => format!("Can't place {tool}: {e}."),
        };
    }

    /// Handles one key press. The quit keys are handled by the main loop.
    pub fn handle_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Left | KeyCode::Char('h') => self.move_cursor(-1, 0),
            KeyCode::Right | KeyCode::Char('l') => self.move_cursor(1, 0),
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(0, -1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(0, 1),
            KeyCode::Char('H') => self.move_cursor(-5, 0),
            KeyCode::Char('L') => self.move_cursor(5, 0),
            KeyCode::Char('K') => self.move_cursor(0, -5),
            KeyCode::Char('J') => self.move_cursor(0, 5),
            KeyCode::Char('f') => self.place(Tool::Food),
            KeyCode::Char('t') => self.place(Tool::Toxin),
            KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => {
                self.message = match self.game.remove(self.cursor) {
                    Ok(refund) => format!("Removed it and got ${refund} back."),
                    Err(e) => format!("Can't remove: {e}."),
                };
            }
            KeyCode::Char(' ') => {
                self.paused = !self.paused;
                self.message = if self.paused { "Paused." } else { "Running." }.into();
            }
            KeyCode::Char('n') if self.paused => self.game.step(),
            KeyCode::Char('+') | KeyCode::Char('=') => self.speed = (self.speed * 2).min(MAX_SPEED),
            KeyCode::Char('-') => self.speed = (self.speed / 2).max(1),
            KeyCode::Char('r') => {
                self.game.reset();
                self.announced_completion = false;
                self.paused = true;
                self.message =
                    "Restarted and paused for planning. Press space to release the spores.".into();
            }
            _ => {}
        }
    }

    /// Advances the simulation by one frame's worth of ticks (unless
    /// paused) and announces the win once.
    pub fn update(&mut self) {
        if !self.paused {
            for _ in 0..self.speed {
                self.game.step();
            }
        }
        if let (Some(tick), false) = (self.game.completed_at(), self.announced_completion) {
            self.announced_completion = true;
            self.message = format!(
                "Network complete at tick {tick} with ${} left! Keep watching it optimize, or press r to replay.",
                self.game.budget()
            );
        }
    }
}

// ========================================================================
// Rendering
// ========================================================================

/// Density characters from empty to densest.
pub const RAMP: [char; 10] = [' ', '.', ':', '-', '=', '+', '*', '#', '%', '@'];

/// 256-color palette entries matching [`RAMP`], dark to bright green.
const GREENS: [u8; 10] = [16, 22, 28, 34, 40, 46, 82, 118, 154, 191];

/// Trail value that maps to the middle of the ramp.
const HALF: f32 = 6.0;

/// Trail values below this are drawn as empty space.
const FLOOR: f32 = 0.05;

/// Maps a trail value to an index into [`RAMP`].
pub fn level(value: f32) -> usize {
    if value.is_nan() || value < FLOOR {
        return 0;
    }
    let s = value / (value + HALF);
    1 + ((s * (RAMP.len() - 1) as f32) as usize).min(RAMP.len() - 2)
}

/// The character for a placed item.
pub fn item_glyph(item: Item) -> char {
    match item {
        Item::Food(FoodKind::City) => 'C',
        Item::Food(FoodKind::Lure) => 'F',
        Item::Toxin => 'X',
    }
}

/// The character drawn at `pos`: an item if one is there, otherwise the
/// trail density.
fn glyph_at(game: &Game, pos: Pos) -> (char, Option<Item>) {
    match game.world().item_at(pos) {
        Some(item) => (item_glyph(item), Some(item)),
        None => (RAMP[level(game.world().trail().get(pos))], None),
    }
}

/// One-line score summary for the status line.
fn summary(game: &Game) -> String {
    let r = game.report();
    let mut s = format!(
        "Seed {} | Tick {} | Budget ${} | Cities {}/{} linked | Efficiency {:.0}% | Network {} cells",
        game.config().seed,
        game.world().tick(),
        game.budget(),
        r.connected,
        r.targets,
        r.efficiency * 100.0,
        r.network_cells,
    );
    if let Some(t) = game.completed_at() {
        s.push_str(&format!(" | Won at tick {t}"));
    }
    s
}

/// Text style of one cell in the interactive UI.
#[derive(Clone, Copy, PartialEq)]
struct Style {
    fg: Color,
    bg: Color,
    bold: bool,
}

fn style_for(c: char, item: Option<Item>, under_cursor: bool) -> Style {
    let (fg, bold) = match item {
        Some(Item::Food(FoodKind::City)) => (Color::Yellow, true),
        Some(Item::Food(FoodKind::Lure)) => (Color::Magenta, true),
        Some(Item::Toxin) => (Color::Red, true),
        None => {
            let i = RAMP.iter().position(|&r| r == c).unwrap_or(0);
            (Color::AnsiValue(GREENS[i]), false)
        }
    };
    let bg = if under_cursor {
        Color::DarkGrey
    } else {
        Color::Reset
    };
    Style { fg, bg, bold }
}

/// Draws the full interactive frame: grid, status, key help, message.
pub fn draw<W: Write>(out: &mut W, app: &App) -> io::Result<()> {
    let game = &app.game;
    let (w, h) = (game.world().width(), game.world().height());
    let mut current: Option<Style> = None;
    for y in 0..h {
        queue!(out, MoveTo(0, y as u16))?;
        for x in 0..w {
            let pos = Pos::new(x, y);
            let (c, item) = glyph_at(game, pos);
            let c = if pos == app.cursor && c == ' ' {
                '+'
            } else {
                c
            };
            let style = style_for(c, item, pos == app.cursor);
            if current != Some(style) {
                let weight = if style.bold {
                    Attribute::Bold
                } else {
                    Attribute::NormalIntensity
                };
                queue!(
                    out,
                    SetAttribute(weight),
                    SetForegroundColor(style.fg),
                    SetBackgroundColor(style.bg)
                )?;
                current = Some(style);
            }
            queue!(out, Print(c))?;
        }
    }
    queue!(out, ResetColor, SetAttribute(Attribute::Reset))?;

    // Pause state and speed go first so they survive on narrow terminals.
    let state = if app.paused { "PAUSED" } else { "Running" };
    let status = format!("{state} x{} | {}", app.speed, summary(game));
    let help = format!(
        "arrows/hjkl move | f food ${} | t toxin ${} | x remove | space pause | n step | +/- speed | r restart | q quit",
        game.cost(Tool::Food),
        game.cost(Tool::Toxin),
    );
    let lines = [status, help, app.message.clone()];
    for (i, line) in lines.iter().enumerate() {
        queue!(
            out,
            MoveTo(0, (h + i) as u16),
            Clear(ClearType::CurrentLine),
            Print(fit(line, app.screen_width))
        )?;
    }
    Ok(())
}

/// Cuts `line` to at most `width` characters.
fn fit(line: &str, width: usize) -> &str {
    match line.char_indices().nth(width) {
        Some((end, _)) => &line[..end],
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slime_mold::GameConfig;

    // ---- Interactive state and keys ----

    fn app() -> App {
        App::new(Game::new(GameConfig {
            width: 30,
            height: 15,
            agents: 50,
            ..GameConfig::default()
        }))
    }

    #[test]
    fn cursor_moves_and_clamps() {
        let mut a = app();
        assert_eq!(a.cursor, Pos::new(15, 7));
        a.handle_key(KeyCode::Right);
        a.handle_key(KeyCode::Char('j'));
        assert_eq!(a.cursor, Pos::new(16, 8));
        for _ in 0..10 {
            a.handle_key(KeyCode::Char('H'));
            a.handle_key(KeyCode::Char('K'));
        }
        assert_eq!(a.cursor, Pos::new(0, 0));
        for _ in 0..10 {
            a.handle_key(KeyCode::Char('L'));
            a.handle_key(KeyCode::Char('J'));
        }
        assert_eq!(a.cursor, Pos::new(29, 14));
    }

    #[test]
    fn placing_and_removing_with_keys() {
        let mut a = app();
        a.cursor = Pos::new(15, 0);
        if a.game.world().item_at(a.cursor).is_some() {
            a.cursor = Pos::new(16, 0);
        }
        a.handle_key(KeyCode::Char('t'));
        assert_eq!(a.game.world().item_at(a.cursor), Some(Item::Toxin));
        assert_eq!(a.game.budget(), 45);
        a.handle_key(KeyCode::Char('x'));
        assert_eq!(a.game.world().item_at(a.cursor), None);
        assert_eq!(a.game.budget(), 47);
    }

    #[test]
    fn starts_paused_for_planning() {
        let mut a = app();
        assert!(a.paused);
        a.update();
        assert_eq!(a.game.world().tick(), 0);
    }

    #[test]
    fn pause_step_and_speed() {
        let mut a = app();
        a.handle_key(KeyCode::Char(' '));
        a.update();
        assert_eq!(a.game.world().tick(), 1);
        a.handle_key(KeyCode::Char(' '));
        a.update();
        assert_eq!(a.game.world().tick(), 1);
        a.handle_key(KeyCode::Char('n'));
        assert_eq!(a.game.world().tick(), 2);
        a.handle_key(KeyCode::Char(' '));
        a.handle_key(KeyCode::Char('+'));
        a.handle_key(KeyCode::Char('+'));
        assert_eq!(a.speed, 4);
        a.update();
        assert_eq!(a.game.world().tick(), 6);
        for _ in 0..10 {
            a.handle_key(KeyCode::Char('+'));
        }
        assert_eq!(a.speed, MAX_SPEED);
        for _ in 0..10 {
            a.handle_key(KeyCode::Char('-'));
        }
        assert_eq!(a.speed, 1);
    }

    #[test]
    fn reset_pauses_for_planning() {
        let mut a = app();
        a.handle_key(KeyCode::Char(' '));
        a.update();
        a.handle_key(KeyCode::Char('r'));
        assert_eq!(a.game.world().tick(), 0);
        assert!(a.paused, "restart pauses for planning");
    }

    // ---- Rendering ----

    #[test]
    fn level_is_monotonic_and_bounded() {
        assert_eq!(level(0.0), 0);
        assert_eq!(level(-3.0), 0);
        assert_eq!(level(f32::NAN), 0);
        assert!(level(0.1) >= 1);
        let mut prev = 0;
        for i in 0..1000 {
            let l = level(i as f32 * 0.5);
            assert!(l >= prev);
            assert!(l < RAMP.len());
            prev = l;
        }
        assert_eq!(level(1e9), RAMP.len() - 1);
    }

    #[test]
    fn fit_cuts_long_lines() {
        assert_eq!(fit("hello", 3), "hel");
        assert_eq!(fit("hello", 5), "hello");
        assert_eq!(fit("hello", 50), "hello");
        assert_eq!(fit("", 4), "");
    }

    #[test]
    fn summary_shows_seed() {
        let game = Game::new(GameConfig {
            width: 20,
            height: 8,
            agents: 0,
            seed: 4242,
            ..GameConfig::default()
        });
        assert!(summary(&game).starts_with("Seed 4242 | Tick 0 |"));
    }

    #[test]
    fn draw_writes_something() {
        let app = App::new(Game::new(GameConfig {
            width: 10,
            height: 5,
            agents: 10,
            ..GameConfig::default()
        }));
        let mut buf = Vec::new();
        draw(&mut buf, &app).unwrap();
        assert!(!buf.is_empty());
    }
}
