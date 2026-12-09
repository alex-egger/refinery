//! The factory that stands on the top edge of the window.
//!
//! The sprite is a grid of palette keys, one per pixel, drawn with half blocks: one pixel per
//! column and two per row. A brick works under a sawtooth roof, a tall stack beside it and a
//! yard in front: chunky and flat-coloured, the way an 8-bit game draws a factory. Its two
//! windows are its eyes and its door is its mouth, and the door is the status light: dark while
//! idle, breathing while the agent thinks, quick while it works. While it works the stack puffs
//! smoke and the yard turns out product, a crate at a time, and both go faster while subagents
//! are out. Idle, nothing moves. An error lights the flare at the top of the stack.
//!
//! Every animation starts when the factory enters its mood, so a crate leaves the yard the
//! moment the agent starts to work. The works stand in the row of the rule it stands on: that
//! row is the upper half of its cells, and the rule shows wherever nothing stands.

use std::{
	cell::Cell as Clock,
	time::{Duration, Instant},
};

use ratatui::{buffer::Cell, style::Color};

use super::{
	state::{LivePart, TurnUiState},
	theme::{
		ACCENT_ERR, ACCENT_OK, ACCENT_WARN, BORDER_DIM, BRICK, BRICK_EDGE, BRICK_SHADE, FLAME,
		ROOF, ROOF_SHADE, STACK, STACK_BAND, STACK_SHADE, TEXT_BRIGHT, TEXT_DIM, WINDOW,
	},
};

/// Sprite size in terminal cells. The last row is shared with the rule it stands on.
pub(crate) const COLS: u16 = 32;
pub(crate) const ROWS: u16 = 7;

const PLANT: [&str; 12] = [
	"................................",
	"................................",
	"RRRRRr..........................",
	".CCcc...........................",
	".CCcc....Rr..Rr..Rr..Rr.........",
	".SSss...RRr.RRr.RRr.RRr.........",
	".SSss..RRRrRRRrRRRrRRRr.........",
	".CCcc..HBBBBBBBBBBBBBBb.........",
	".CCcc..HBBWWBBBBBWWBBBb.........",
	".CCcc..HBBWWBDDDBWWBBBb.........",
	".CCcc..HBBBBBDDDBBBBBBb.........",
	".CCcc..bbbbbbDDDbbbbbbb.........",
];
/// Where the works stand on the rule, one pixel to a column.
const GROUND: &str = ".####..################.........";
/// The mouth of the stack: its rim. Smoke rises from the row above it.
const STACK_MOUTH: (usize, usize) = (2, 2);
/// Where the stack's flare burns: the row above its mouth.
const FLARE_ROW: usize = 1;
/// The first column of the yard. A crate rolls from there to the edge of the sprite and is gone.
const YARD: usize = 24;
/// How wide a crate is, in pixels.
const CRATE_COLS: usize = 3;
/// The column of a crate, and its colour.
type Crate = (usize, Color);

/// What the factory is doing. The first five follow the agent; the last two are brief reactions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mood {
	Idle,
	Thinking,
	Working,
	Watching,
	Sleeping,
	Startled,
	Pleased,
}

#[derive(Debug)]
pub(crate) struct Mascot {
	/// The mood being drawn, and when the factory entered it.
	entered: Clock<Option<(Mood, Instant)>>,
	reaction: Option<(Mood, Instant)>,
}

impl Default for Mascot {
	fn default() -> Self {
		Self::new()
	}
}

impl Mascot {
	pub fn new() -> Self {
		Self {
			entered: Clock::new(None),
			reaction: None,
		}
	}

	/// An error was printed: the flare lights for a moment.
	pub fn startle(&mut self) {
		self.reaction = Some((Mood::Startled, Instant::now()));
	}

	/// A turn landed: its product leaves the yard.
	pub fn please(&mut self) {
		self.reaction = Some((Mood::Pleased, Instant::now()));
	}

	/// The mood for this frame. A reaction wins over whatever the agent is doing.
	pub fn mood(&self, turn: Option<&TurnUiState>) -> Mood {
		if let Some((mood, since)) = self.reaction {
			let lasts = match mood {
				Mood::Startled => 700,
				Mood::Pleased => 900,
				_ => 0,
			};
			if since.elapsed() < Duration::from_millis(lasts) {
				return mood;
			}
		}
		match turn {
			None => Mood::Idle,
			Some(turn) => {
				if matches!(turn.live, LivePart::Backoff { .. }) {
					Mood::Sleeping
				} else if crate::swarm::delegate::active_subagent_count() > 0 {
					Mood::Watching
				} else if !turn.active_tools.is_empty() {
					Mood::Working
				} else {
					Mood::Thinking
				}
			}
		}
	}

	/// The sprite for this frame: [`ROWS`] rows of [`COLS`] cells. The last row is the rule it
	/// stands on, with the works' feet in it.
	pub fn frame(&self, mood: Mood, tick: usize) -> Vec<Vec<Cell>> {
		let (been, entered) = entered_for(self.entered.get(), mood, Instant::now());
		self.entered.set(entered);
		self.frame_at(mood, tick, been)
	}

	/// [`frame`](Self::frame) after the factory has been in `mood` for `been` seconds, so a test
	/// can hold the clock still.
	fn frame_at(&self, mood: Mood, tick: usize, been: f32) -> Vec<Vec<Cell>> {
		let (plant, feet) = self.pixels(mood, tick, been);
		let mut rows = Vec::with_capacity(usize::from(ROWS));
		for row in 0..usize::from(ROWS) {
			let on_rule = row + 1 == usize::from(ROWS);
			let mut cells = Vec::with_capacity(usize::from(COLS));
			for x in 0..usize::from(COLS) {
				let (top, bottom) = if on_rule {
					(feet[x], None)
				} else {
					(plant[row * 2][x], plant[row * 2 + 1][x])
				};
				cells.push(match (top, bottom) {
					(None, _) if on_rule => rule(),
					(None, None) => Cell::default(),
					(None, Some(b)) => cell("▄", b, None),
					(Some(t), None) => cell("▀", t, None),
					(Some(t), Some(b)) if t == b => cell("█", t, None),
					(Some(t), Some(b)) => cell("▀", t, Some(b)),
				});
			}
			rows.push(cells);
		}
		rows
	}

	/// The rule it stands on, to the width given: one row of cells.
	pub fn rule(width: usize) -> Vec<Cell> {
		vec![rule(); width]
	}

	/// Every pixel of the works, the rows above the rule, and its feet in the rule's row.
	fn pixels(
		&self,
		mood: Mood,
		tick: usize,
		been: f32,
	) -> (Vec<Vec<Option<Color>>>, Vec<Option<Color>>) {
		let mut plant: Vec<Vec<Option<Color>>> = PLANT
			.iter()
			.map(|row| {
				row.chars()
					.map(|key| match key {
						'H' => Some(BRICK_EDGE),
						'B' => Some(BRICK),
						'b' => Some(BRICK_SHADE),
						'R' => Some(ROOF),
						'r' => Some(ROOF_SHADE),
						'C' => Some(STACK),
						'c' => Some(STACK_SHADE),
						'S' => Some(STACK_BAND),
						's' => Some(mix(STACK_BAND, BORDER_DIM, 0.3)),
						'W' => Some(WINDOW),
						'D' => Some(door(mood, been)),
						_ => None,
					})
					.collect()
			})
			.collect();
		// The feet carry on the course the works stand on, so the base reads as one band.
		let bottom = plant[PLANT.len() - 1].clone();
		let mut feet: Vec<Option<Color>> = GROUND
			.chars()
			.enumerate()
			.map(|(x, foot)| (foot == '#').then(|| bottom[x]).flatten())
			.collect();

		// The stack puffs while the works run. A full puff is two pixels wide and leans with the
		// wind: a dimmer pixel beside it, downwind. A wisp is one.
		for puff in puffs(mood, been) {
			let thick = mix(TEXT_BRIGHT, TEXT_DIM, puff.age / 2.0);
			let colour = mix(thick, BORDER_DIM, puff.thin);
			let width = if puff.thin == 0.0 { 2 } else { 1 };
			for dx in 0..width {
				if let Some(above) = plant
					.get_mut(puff.y)
					.and_then(|row| row.get_mut(puff.x + dx))
				{
					*above = Some(colour);
				}
			}
			if width == 2
				&& let Some(beside) = plant
					.get_mut(puff.y)
					.and_then(|row| row.get_mut(puff.x + width))
			{
				*beside = Some(mix(colour, BORDER_DIM, 0.45));
			}
		}

		// An error: the flare burns wide on the rim, and its tongue flickers, a colour every two
		// frames.
		if mood == Mood::Startled {
			for x in [STACK_MOUTH.0 - 1, STACK_MOUTH.0, STACK_MOUTH.0 + 1] {
				plant[FLARE_ROW][x] = Some(ACCENT_WARN);
			}
			plant[FLARE_ROW - 1][STACK_MOUTH.0] = Some(if (tick / 2).is_multiple_of(2) {
				ACCENT_ERR
			} else {
				TEXT_BRIGHT
			});
		}

		// The yard: what the agent's work turns out. A crate stands on the rule under a lit lid,
		// its downwind side in shade.
		let row = PLANT.len() - 1;
		for (x, colour) in crates(mood, been) {
			for dx in 0..CRATE_COLS {
				let Some(px) = x.checked_add(dx).filter(|px| *px < usize::from(COLS)) else {
					continue;
				};
				let body = if dx + 1 == CRATE_COLS {
					mix(colour, BORDER_DIM, 0.4)
				} else {
					colour
				};
				plant[row][px] = Some(body);
				feet[px] = Some(body);
				plant[row - 1][px] = Some(mix(body, TEXT_BRIGHT, 0.28));
			}
		}

		(plant, feet)
	}
}

/// How long the factory has been in `mood`: counted from when it entered it, which is now if
/// that is this frame. Also what to remember for the next one.
fn entered_for(
	entered: Option<(Mood, Instant)>,
	mood: Mood,
	now: Instant,
) -> (f32, Option<(Mood, Instant)>) {
	match entered {
		Some((since, at)) if since == mood => {
			(now.saturating_duration_since(at).as_secs_f32(), entered)
		}
		_ => (0.0, Some((mood, now))),
	}
}

/// A cell for one sprite column: `fg` on the top half, `bg` under it.
fn cell(symbol: &'static str, fg: Color, bg: Option<Color>) -> Cell {
	let mut cell = Cell::new(symbol);
	cell.set_fg(fg);
	if let Some(bg) = bg {
		cell.set_bg(bg);
	}
	cell
}

/// The rule at the top of the window, one cell of it.
fn rule() -> Cell {
	cell("─", BORDER_DIM, None)
}

/// The door while the agent is busy: dark and flame, back and forth.
fn glow(phase: f32) -> Color {
	mix(BORDER_DIM, FLAME, 0.45 + 0.45 * phase.sin())
}

/// The door in a mood, after `been` seconds in it.
fn door(mood: Mood, been: f32) -> Color {
	match mood {
		Mood::Idle | Mood::Sleeping => BORDER_DIM,
		Mood::Thinking => glow(been * 3.2),
		Mood::Working => glow(been * 11.0),
		Mood::Watching => glow(been * 14.0),
		Mood::Startled => TEXT_BRIGHT,
		Mood::Pleased => mix(FLAME, BORDER_DIM, (been / 0.9).clamp(0.0, 1.0)),
	}
}

/// One puff of smoke: where it is, and how old, 0 at the mouth of the stack and 2 when it is gone.
struct Puff {
	x: usize,
	y: usize,
	age: f32,
	/// How thin it is: 0 is a full puff and 1 a wisp.
	thin: f32,
}

/// How the stack smokes in a mood: the time a puff takes to rise one pixel row, the time between
/// two puffs, and how thin they are.
fn smoking(mood: Mood) -> Option<(f32, f32, f32)> {
	match mood {
		Mood::Thinking => Some((0.6, 1.3, 0.45)),
		Mood::Working => Some((0.42, 0.42, 0.0)),
		Mood::Watching => Some((0.24, 0.24, 0.0)),
		Mood::Sleeping => Some((1.1, 2.6, 0.7)),
		Mood::Idle | Mood::Startled | Mood::Pleased => None,
	}
}

/// The puffs aloft: each rises a row in its time, drifts a column as it goes, and is gone two
/// rows up.
fn puffs(mood: Mood, been: f32) -> Vec<Puff> {
	let Some((rise, every, thin)) = smoking(mood) else {
		return Vec::new();
	};
	let (mouth_x, mouth_y) = STACK_MOUTH;
	let mut age = (been % every) / rise;
	let mut out = Vec::new();
	while age < 2.0 {
		let rows_up = age.floor();
		out.push(Puff {
			x: mouth_x + rows_up as usize + usize::from(age - rows_up >= 0.5),
			y: mouth_y - 1 - rows_up as usize,
			age,
			thin,
		});
		age += every / rise;
	}
	out
}

/// The crates in the yard, and their colour. A crate leaves the works every so often and rolls a
/// column at a time until it is off the edge.
fn crates(mood: Mood, been: f32) -> Vec<Crate> {
	// How often a crate leaves, how many seconds a column takes it, its colour, and how many
	// leave at the most.
	let (every, speed, colour, most) = match mood {
		Mood::Working => (0.9, 0.13, FLAME, usize::MAX),
		Mood::Watching => (0.4, 0.1, FLAME, usize::MAX),
		// A finished turn ships three, the last of them off the edge before the reaction ends.
		Mood::Pleased => (0.2, 0.05, ACCENT_OK, 3),
		Mood::Idle | Mood::Thinking | Mood::Sleeping | Mood::Startled => return Vec::new(),
	};
	// A crate is wider than one pixel, so it leaves the yard that much before the edge.
	let yard = (usize::from(COLS) - YARD - (CRATE_COLS - 1)) as f32;
	(0..(been / every) as usize + 1)
		.take(most)
		.filter_map(|item| {
			let rolled = (been - item as f32 * every) / speed;
			(rolled >= 0.0 && rolled < yard).then_some((YARD + rolled as usize, colour))
		})
		.collect()
}

fn mix(a: Color, b: Color, t: f32) -> Color {
	let (ar, ag, ab) = rgb(a);
	let (br, bg, bb) = rgb(b);
	Color::Rgb(
		(ar as f32 + (br as f32 - ar as f32) * t).round() as u8,
		(ag as f32 + (bg as f32 - ag as f32) * t).round() as u8,
		(ab as f32 + (bb as f32 - ab as f32) * t).round() as u8,
	)
}

fn rgb(c: Color) -> (u8, u8, u8) {
	match c {
		Color::Rgb(r, g, b) => (r, g, b),
		_ => (0, 0, 0),
	}
}

#[cfg(test)]
mod tests;
