//! Ember, the salamander that perches on the top edge of the window.
//!
//! The sprite is a grid of palette keys, one per pixel, drawn with half blocks: one pixel per
//! column and two per row. She is in the TUI's own slate, lit from above, with a cyan eye and a
//! cyan crest along her back. The crest is the status light: dark while idle, breathing while the
//! agent thinks, quick while it works, with a spark running along it while subagents are out.
//!
//! Her legs stand in the row of the rule she perches on: that row is the upper half of its cells,
//! and the rule shows wherever a leg is not.

use std::time::{Duration, Instant};

use ratatui::{buffer::Cell, style::Color};

use super::{
	state::{LivePart, TurnUiState},
	theme::{BORDER_DIM, BRAND_CYAN, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED},
};

/// Sprite size in terminal cells. The last row is shared with the rule she stands on.
pub(crate) const COLS: u16 = 20;
pub(crate) const ROWS: u16 = 3;
/// Top-left pixel of the eye.
const EYE: (usize, usize) = (15, 2);
/// The crest: one pixel in each of these columns, tail to head. It is the top of her hump and
/// the top of her head, the two places her back rises.
const CREST: [usize; 6] = [9, 10, 14, 15, 16, 17];

/// The body without its eye, one key per pixel: two pixels to a cell row. `.` shows the terminal
/// behind it.
const BODY: [&str; 4] = [
	".........cc...cccc..",
	"....BBBBBBBBBBBBBBBB",
	"....BBBBbbbbbbbbbbBB",
	".BBBBBBbbbbbbbbbbbB.",
];
/// Her legs and the tip of her tail: one pixel to a column, the upper half of the rule's row.
const FEET: &str = "DD....d........d....";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Px {
	Clear,
	Skin,
	Shade,
	/// The status light, along her back.
	Crest,
	Leg,
	/// The tip of her tail, which lifts when she moves it.
	Tail,
	Eye,
}

impl Px {
	fn parse(ch: char) -> Self {
		match ch {
			'B' => Self::Skin,
			'b' => Self::Shade,
			'c' => Self::Crest,
			'd' => Self::Leg,
			'D' => Self::Tail,
			_ => Self::Clear,
		}
	}

	fn color(self, x: usize, crest: &impl Fn(usize) -> Color, eye: Color) -> Option<Color> {
		Some(match self {
			Self::Clear => return None,
			Self::Skin => TEXT_MUTED,
			Self::Shade | Self::Leg | Self::Tail => TEXT_DIM,
			Self::Crest => crest(x),
			Self::Eye => eye,
		})
	}
}

/// What Ember is doing. The first five follow the agent; the last two are brief reactions.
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
	reaction: Option<(Mood, Instant)>,
	next_blink: Instant,
	blinks: u64,
	blink_until: Instant,
	born: Instant,
	/// Where the eye points, -1 (left) to 1 (right), eased toward the caret.
	look: f32,
	look_target: f32,
}

impl Default for Mascot {
	fn default() -> Self {
		Self::new()
	}
}

impl Mascot {
	pub fn new() -> Self {
		let now = Instant::now();
		Self {
			reaction: None,
			next_blink: now + Duration::from_millis(2400),
			blinks: 0,
			blink_until: now,
			born: now,
			look: 0.0,
			look_target: 0.0,
		}
	}

	/// An error was printed: a short startle.
	pub fn startle(&mut self) {
		self.reaction = Some((Mood::Startled, Instant::now()));
	}

	/// A turn landed: a moment of pleasure.
	pub fn please(&mut self) {
		self.reaction = Some((Mood::Pleased, Instant::now()));
	}

	/// Follow the caret: column `col` of `width` columns in the input box.
	pub fn watch_caret(&mut self, col: usize, width: usize) {
		let centre = (width.saturating_sub(1) as f32) / 2.0;
		self.look_target = if centre <= 0.0 {
			0.0
		} else {
			((col as f32 - centre) / centre).clamp(-1.0, 1.0)
		};
	}

	/// Advance by one animation tick.
	pub fn step(&mut self) {
		let now = Instant::now();
		if now >= self.next_blink {
			self.blink_until = now + Duration::from_millis(130);
			// A different wait each time, so the blinks never fall into a rhythm.
			self.blinks = self.blinks.wrapping_add(1);
			self.next_blink =
				now + Duration::from_millis(2_400 + (self.blinks * 1_370) % 3_600);
		}
		self.look += (self.look_target - self.look) * 0.35;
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
				} else if crate::loop_v1::swarm::delegate::active_subagent_count() > 0 {
					Mood::Watching
				} else if !turn.active_tools.is_empty() {
					Mood::Working
				} else {
					Mood::Thinking
				}
			}
		}
	}

	/// The sprite for this frame: [`ROWS`] rows of [`COLS`] cells. The last row is the rule she
	/// stands on, with her legs in it.
	pub fn frame(&self, mood: Mood, tick: usize) -> Vec<Vec<Cell>> {
		let since = Instant::now()
			.saturating_duration_since(self.born)
			.as_secs_f32();
		let mut px: Vec<Vec<Px>> = BODY
			.iter()
			.map(|row| row.chars().map(Px::parse).collect())
			.collect();
		let mut feet: Vec<Px> = FEET.chars().map(Px::parse).collect();

		// The crest is the status light. One spark runs tail to head while subagents are out.
		let spark = (since * 10.0) as usize % CREST.len();
		let crest = |x: usize| match mood {
			Mood::Idle | Mood::Sleeping => TEXT_MUTED,
			Mood::Thinking => glow(since * 3.2),
			Mood::Working => glow(since * 11.0),
			Mood::Watching if x == CREST[spark] => BRAND_CYAN,
			Mood::Watching => mix(TEXT_MUTED, BRAND_CYAN, 0.35),
			Mood::Startled => BRAND_CYAN,
			Mood::Pleased => mix(
				BRAND_CYAN,
				TEXT_MUTED,
				self.reaction.map_or(0.0, |(_, at)| {
					(at.elapsed().as_secs_f32() / 0.9).clamp(0.0, 1.0)
				}),
			),
		};
		let eye = if mood == Mood::Startled {
			TEXT_BRIGHT
		} else {
			BRAND_CYAN
		};

		// The eye: where it points, and whether it is open. A closed eye is not drawn.
		let (dx, dy) = match mood {
			Mood::Idle => (self.look.round() as i32, 0),
			Mood::Thinking => (0, -1),
			Mood::Working => (1, 0),
			Mood::Watching => (if (tick / 10).is_multiple_of(2) { -1 } else { 1 }, 0),
			Mood::Sleeping | Mood::Startled | Mood::Pleased => (0, 0),
		};
		let pleased_blink = mood == Mood::Pleased && {
			let phase = since.rem_euclid(0.42);
			(0.0..=0.13).contains(&phase) || (0.26..=0.39).contains(&phase)
		};
		let blinking =
			Instant::now() < self.blink_until || mood == Mood::Sleeping || pleased_blink;
		if !blinking {
			let x = EYE.0 as i32 + dx;
			let y = (EYE.1 as i32 + dy).clamp(0, BODY.len() as i32 - 1);
			if let Some(slot) = usize::try_from(x)
				.ok()
				.and_then(|x| px[y as usize].get_mut(x))
			{
				*slot = Px::Eye;
			}
		}

		// The tail: a slow sway when idle, quick while the agent works, a wag when pleased. It
		// moves at the end of each spell, so she starts at rest.
		let sway = match mood {
			Mood::Idle | Mood::Sleeping => Some((3.2, 0.35)),
			Mood::Thinking => Some((2.0, 0.3)),
			Mood::Working => Some((0.9, 0.25)),
			Mood::Watching => Some((1.2, 0.25)),
			Mood::Pleased => Some((0.24, 0.12)),
			Mood::Startled => None,
		};
		if sway.is_some_and(|(period, hold)| since.rem_euclid(period) >= period - hold) {
			// The tip lifts off the rule and lies along the tail.
			feet[..2].fill(Px::Clear);
			px[BODY.len() - 1][..2].fill(Px::Tail);
		}
		// A startle shakes the body a column either way.
		let shake = match (mood, tick % 4) {
			(Mood::Startled, 0) => -1,
			(Mood::Startled, 2) => 1,
			_ => 0,
		};

		let mut rows = Vec::with_capacity(usize::from(ROWS));
		for row in 0..usize::from(ROWS) {
			let on_rule = row + 1 == usize::from(ROWS);
			let mut cells = Vec::with_capacity(usize::from(COLS));
			for x in 0..usize::from(COLS) {
				let sx = x as i32 - shake;
				let (top, bottom) = if on_rule {
					(pixel(&feet, sx, &crest, eye), None)
				} else {
					(
						pixel(&px[row * 2], sx, &crest, eye),
						pixel(&px[row * 2 + 1], sx, &crest, eye),
					)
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

	/// The rule she stands on, to the width given: one row of cells.
	pub fn rule(width: usize) -> Vec<Cell> {
		vec![rule(); width]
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

/// The crest while the agent is busy: slate and cyan, back and forth.
fn glow(phase: f32) -> Color {
	mix(TEXT_MUTED, BRAND_CYAN, 0.45 + 0.45 * phase.sin())
}

fn pixel(row: &[Px], x: i32, crest: &impl Fn(usize) -> Color, eye: Color) -> Option<Color> {
	let x = usize::try_from(x).ok()?;
	row.get(x)?.color(x, crest, eye)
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
mod tests {
	use super::*;

	const MOODS: [Mood; 7] = [
		Mood::Idle,
		Mood::Thinking,
		Mood::Working,
		Mood::Watching,
		Mood::Sleeping,
		Mood::Startled,
		Mood::Pleased,
	];

	/// Cells of the sprite drawn in the accent.
	fn lit(mascot: &Mascot, mood: Mood, tick: usize) -> usize {
		mascot
			.frame(mood, tick)
			.iter()
			.flatten()
			.filter(|c| c.fg == BRAND_CYAN)
			.count()
	}

	#[test]
	fn the_sprite_keeps_its_size_in_every_mood() {
		let mascot = Mascot::new();
		for mood in MOODS {
			for tick in 0..8 {
				let rows = mascot.frame(mood, tick);
				assert_eq!(rows.len(), usize::from(ROWS), "{mood:?}");
				assert!(
					rows.iter().all(|r| r.len() == usize::from(COLS)),
					"{mood:?} tick {tick}"
				);
			}
		}
	}

	#[test]
	fn the_body_is_rectangular_and_the_crest_runs_along_it() {
		assert_eq!(BODY.len(), 2 * (usize::from(ROWS) - 1));
		assert!(BODY.iter().all(|r| r.chars().count() == usize::from(COLS)));
		assert_eq!(FEET.chars().count(), usize::from(COLS));
		for row in BODY {
			for (x, ch) in row.chars().enumerate() {
				if ch == 'c' {
					assert!(CREST.contains(&x), "stray crest at {x}");
				}
			}
		}
		for x in CREST {
			let on_crest = BODY
				.iter()
				.filter(|row| row.chars().nth(x) == Some('c'))
				.count();
			assert_eq!(on_crest, 1, "column {x}");
		}
	}

	#[test]
	fn the_legs_stand_in_the_rule_and_it_shows_between_them() {
		let feet = FEET.chars().filter(|c| *c != '.').count();
		let last = Mascot::new().frame(Mood::Idle, 0).pop().unwrap();
		let standing = last.iter().filter(|c| c.symbol() == "▀").count();
		let showing = last.iter().filter(|c| c.symbol() == "─").count();
		assert_eq!(standing, feet);
		assert_eq!(standing + showing, usize::from(COLS));
	}

	#[test]
	fn the_crest_is_dark_until_the_agent_is_busy() {
		let mascot = Mascot::new();
		// Idle, only the eye is in the accent; asleep, not even that.
		assert_eq!(lit(&mascot, Mood::Idle, 0), 1);
		assert_eq!(lit(&mascot, Mood::Sleeping, 0), 0);
		// Startled, the whole crest flares, and the eye goes white.
		assert_eq!(lit(&mascot, Mood::Startled, 0), CREST.len());
		// While a spark runs, it and the eye are the only two in the accent.
		assert_eq!(lit(&mascot, Mood::Watching, 0), 2);
	}

	#[test]
	fn the_eyes_follow_the_caret_within_the_face() {
		let mut mascot = Mascot::new();
		for col in [0, 7, 15] {
			mascot.watch_caret(col, 16);
			for _ in 0..12 {
				mascot.step();
			}
			assert!((-1.0..=1.0).contains(&mascot.look));
		}
	}
}
