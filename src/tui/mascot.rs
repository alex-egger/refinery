//! The refinery that stands on the top edge of the window.
//!
//! The sprite is a grid of palette keys, one per pixel, drawn with half blocks: one pixel per
//! column and two per row. A column with a firebox, a stack, a tank and a yard beside them, in
//! the TUI's own slate, lit from the left. The firebox is the status light: dark while idle,
//! breathing while the agent thinks, quick while it works. While it works the stack puffs smoke
//! and the yard turns out product, a drum at a time, and both go faster while subagents are
//! out. Idle, nothing moves. An error lights the flare at the top of the stack.
//!
//! Every animation starts when the plant enters its mood, so a drum leaves the yard the moment
//! the agent starts to work. The plant stands in the row of the rule it stands on: that row is
//! the upper half of its cells, and the rule shows wherever nothing stands.

use std::{
	cell::Cell as Clock,
	time::{Duration, Instant},
};

use ratatui::{buffer::Cell, style::Color};

use super::{
	state::{LivePart, TurnUiState},
	theme::{
		ACCENT_ERR, ACCENT_OK, ACCENT_WARN, BORDER_DIM, BRAND_CYAN, TEXT_BODY, TEXT_BRIGHT,
		TEXT_DIM, TEXT_MUTED,
	},
};

/// Sprite size in terminal cells. The last row is shared with the rule it stands on.
pub(crate) const COLS: u16 = 20;
pub(crate) const ROWS: u16 = 3;

/// The plant without what moves: the pixel rows above the rule. `.` shows the terminal behind
/// it, `S` is steel the light reaches, `s` steel in shade, `F` the firebox.
const PLANT: [&str; 4] = [
	".S..................",
	"SSS.................",
	"SsFsSs.sSSSS........",
	"SsF.Ss..Ssssss......",
];
/// Where the plant stands on the rule, one pixel to a column.
const GROUND: &str = "###.##..######......";
/// The mouth of the stack: its top row. Smoke rises from the row above it.
const STACK_MOUTH: (usize, usize) = (5, 2);
/// Where the stack's flare burns: the row above its mouth.
const FLARE_ROW: usize = 1;
/// The first column of the yard. A drum rolls from there to the edge of the sprite and is gone.
const YARD: usize = 14;
/// The column of a drum, and its colour.
type Drum = (usize, Color);

/// What the refinery is doing. The first five follow the agent; the last two are brief reactions.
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
	/// The mood being drawn, and when the plant entered it.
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
	/// stands on, with the plant's feet in it.
	pub fn frame(&self, mood: Mood, tick: usize) -> Vec<Vec<Cell>> {
		let (been, entered) = entered_for(self.entered.get(), mood, Instant::now());
		self.entered.set(entered);
		self.frame_at(mood, tick, been)
	}

	/// [`frame`](Self::frame) after the plant has been in `mood` for `been` seconds, so a test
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

	/// Every pixel of the plant, the rows above the rule, and its feet in the rule's row.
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
						'S' => Some(TEXT_MUTED),
						's' => Some(TEXT_DIM),
						'F' => Some(firebox(mood, been)),
						_ => None,
					})
					.collect()
			})
			.collect();
		let mut feet: Vec<Option<Color>> = GROUND
			.chars()
			.map(|foot| (foot == '#').then_some(TEXT_DIM))
			.collect();

		// The stack puffs while the plant runs.
		for puff in puffs(mood, been) {
			let thick = mix(TEXT_BODY, TEXT_DIM, puff.age / 2.0);
			let colour = mix(thick, BORDER_DIM, puff.thin);
			if let Some(above) = plant.get_mut(puff.y).and_then(|row| row.get_mut(puff.x)) {
				*above = Some(colour);
			}
			// A full puff leans with the wind: a dimmer pixel beside it, downwind.
			if puff.thin == 0.0
				&& let Some(beside) = plant
					.get_mut(puff.y)
					.and_then(|row| row.get_mut(puff.x + 1))
			{
				*beside = Some(mix(colour, BORDER_DIM, 0.45));
			}
		}

		// An error: the flare, and it flickers.
		if mood == Mood::Startled {
			for x in [STACK_MOUTH.0 - 1, STACK_MOUTH.0] {
				plant[FLARE_ROW][x] = Some(ACCENT_WARN);
			}
			plant[FLARE_ROW - 1][STACK_MOUTH.0] = Some(if tick.is_multiple_of(2) {
				ACCENT_ERR
			} else {
				TEXT_BRIGHT
			});
		}

		// The yard: what the agent's work turns out. A drum is a square on the rule.
		for (x, colour) in drums(mood, been) {
			plant[PLANT.len() - 1][x] = Some(colour);
			feet[x] = Some(colour);
		}

		(plant, feet)
	}
}

/// How long the plant has been in `mood`: counted from when it entered it, which is now if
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

/// The firebox while the agent is busy: slate and cyan, back and forth.
fn glow(phase: f32) -> Color {
	mix(TEXT_MUTED, BRAND_CYAN, 0.45 + 0.45 * phase.sin())
}

/// The firebox in a mood, after `been` seconds in it.
fn firebox(mood: Mood, been: f32) -> Color {
	match mood {
		Mood::Idle | Mood::Sleeping => BORDER_DIM,
		Mood::Thinking => glow(been * 3.2),
		Mood::Working => glow(been * 11.0),
		Mood::Watching => glow(been * 14.0),
		Mood::Startled => TEXT_BRIGHT,
		Mood::Pleased => mix(BRAND_CYAN, BORDER_DIM, (been / 0.9).clamp(0.0, 1.0)),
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

/// The drums in the yard, and their colour. A drum leaves the plant every so often and rolls a
/// column at a time until it is off the edge.
fn drums(mood: Mood, been: f32) -> Vec<Drum> {
	// How often a drum leaves, how many seconds a column takes it, its colour, and how many leave
	// at the most.
	let (every, speed, colour, most) = match mood {
		Mood::Working => (0.9, 0.14, BRAND_CYAN, usize::MAX),
		Mood::Watching => (0.45, 0.12, BRAND_CYAN, usize::MAX),
		// A finished turn ships six, the last of them off the edge before the reaction ends.
		Mood::Pleased => (0.1, 0.06, ACCENT_OK, 6),
		Mood::Idle | Mood::Thinking | Mood::Sleeping | Mood::Startled => return Vec::new(),
	};
	let yard = (usize::from(COLS) - YARD) as f32;
	(0..(been / every) as usize + 1)
		.take(most)
		.filter_map(|drum| {
			let rolled = (been - drum as f32 * every) / speed;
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
