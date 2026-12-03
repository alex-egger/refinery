//! Ember, the salamander that stands on the input box.
//!
//! The sprite is a grid of palette keys, one per pixel, drawn with half blocks: one pixel per
//! column and two per row. Every frame composes the body, the eyes, and the ember on the
//! forehead, which doubles as the status light. The feet are drawn separately, on the border.

use std::time::{Duration, Instant};

use ratatui::{buffer::Cell, style::Color};

use super::state::{LivePart, TurnUiState};

/// Sprite size in terminal cells.
pub(crate) const COLS: u16 = 20;
pub(crate) const ROWS: u16 = 5;
/// The foot: where it starts on the box border and how many columns it covers.
const FOOT_X: [u16; 2] = [4, 13];
const FOOT_W: usize = 3;

const SKIN: Color = Color::Rgb(232, 118, 74);
const SHADE: Color = Color::Rgb(184, 78, 48);
const LIGHT: Color = Color::Rgb(250, 192, 152);
const BLUSH: Color = Color::Rgb(250, 176, 100);
const EMBER_DIM: Color = Color::Rgb(206, 108, 48);
const EMBER_LIT: Color = Color::Rgb(255, 224, 100);
const EYE: Color = Color::Rgb(14, 16, 22);
const SHINE: Color = Color::Rgb(238, 244, 250);

/// The body without its eyes, one key per pixel. `.` shows the terminal behind it. The last
/// row only shows while the body rises for a breath.
const BODY: [&str; 11] = [
	".......ssssss.......",
	"....sssseessssss....",
	"..sssssseccessssss..",
	".ssssssssccssssssss.",
	".ssssssssssssssssss.",
	".ssssssssssssssssss.",
	".ssssssssssssssssss.",
	".sbbssssdssdssssbbs.",
	"..sssssssddsssssss..",
	"...ssssssssssssss...",
	"..ssssssssssssssss..",
];
const PW: usize = 20;
const PH: usize = 11;
/// Top-left pixel of each eye. Eyes are 3×3 and are drawn over the body.
const EYE_X: [usize; 2] = [4, 13];
const EYE_Y: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Px {
	Clear,
	Skin,
	Shade,
	Blush,
	/// The core of the ember; the ring around it is `Ember`.
	EmberCore,
	Ember,
	Eye,
	Shine,
}

impl Px {
	fn parse(ch: char) -> Self {
		match ch {
			's' => Self::Skin,
			'd' => Self::Shade,
			'b' => Self::Blush,
			'c' => Self::EmberCore,
			'e' => Self::Ember,
			_ => Self::Clear,
		}
	}

	fn color(self, ember: Color) -> Option<Color> {
		Some(match self {
			Self::Clear => return None,
			Self::Skin => SKIN,
			Self::Shade => SHADE,
			Self::Blush => BLUSH,
			Self::EmberCore => ember,
			Self::Ember => mix(ember, Color::Rgb(255, 240, 170), 0.45),
			Self::Eye => EYE,
			Self::Shine => SHINE,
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
	/// Where the eyes point, -1 (left) to 1 (right), eased toward the caret.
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
				} else if crate::loop_v1::tools::delegate::active_subagent_count() > 0 {
					Mood::Watching
				} else if !turn.active_tools.is_empty() {
					Mood::Working
				} else {
					Mood::Thinking
				}
			}
		}
	}

	/// The sprite for this frame: [`ROWS`] rows of [`COLS`] cells.
	pub fn frame(&self, mood: Mood, tick: usize) -> Vec<Vec<Cell>> {
		let since = Instant::now()
			.saturating_duration_since(self.born)
			.as_secs_f32();
		let mut px = vec![vec![Px::Clear; PW]; PH];
		for (y, row) in BODY.iter().enumerate() {
			for (x, ch) in row.chars().enumerate() {
				px[y][x] = Px::parse(ch);
			}
		}

		// The ember is the status light: still when idle, pulsing while the agent works.
		let ember = match mood {
			Mood::Idle | Mood::Sleeping => EMBER_DIM,
			Mood::Thinking => pulse(since * 3.2),
			Mood::Watching => pulse(since * 7.0),
			Mood::Working => pulse(since * 11.0),
			Mood::Startled => EMBER_LIT,
			Mood::Pleased => mix(
				EMBER_DIM,
				EMBER_LIT,
				self.reaction.map_or(0.0, |(_, at)| {
					(1.0 - at.elapsed().as_secs_f32() / 0.9).clamp(0.0, 1.0)
				}),
			),
		};

		// Eyes: where they point, and whether they are open.
		let (dx, dy) = match mood {
			Mood::Idle => (self.look.round() as i32, 0),
			Mood::Thinking => (if (since * 1.1).sin() > 0.0 { 1 } else { -1 }, -1),
			Mood::Working => (if self.look_target < 0.0 { -1 } else { 1 }, 1),
			Mood::Watching => (if (tick / 10).is_multiple_of(2) { -1 } else { 1 }, 0),
			Mood::Sleeping | Mood::Startled | Mood::Pleased => (0, 0),
		};
		let pleased_blink = mood == Mood::Pleased && {
			let phase = since.rem_euclid(0.42);
			(0.0..=0.13).contains(&phase) || (0.26..=0.39).contains(&phase)
		};
		let blinking =
			Instant::now() < self.blink_until || mood == Mood::Sleeping || pleased_blink;
		for base in EYE_X {
			let x0 = base as i32 + dx;
			let y0 = (EYE_Y as i32 + dy).clamp(0, PH as i32 - 3);
			for yy in 0..3 {
				for xx in 0..3 {
					if let Some(slot) = px
						.get_mut((y0 + yy) as usize)
						.and_then(|row| row.get_mut((x0 + xx) as usize))
					{
						// A closed eye is a single dark line; the rest of it is skin again.
						*slot = match (blinking, yy) {
							(true, 1) => Px::Eye,
							(true, _) => Px::Skin,
							(false, _) => Px::Eye,
						};
					}
				}
			}
			if !blinking {
				for (xx, yy) in [(0, 0), (1, 0), (2, 2)] {
					if let Some(slot) = px
						.get_mut((y0 + yy) as usize)
						.and_then(|row| row.get_mut((x0 + xx) as usize))
					{
						*slot = Px::Shine;
					}
				}
			}
		}

		// A breath when idle; a startle shakes the body a column either way.
		if mood == Mood::Idle && since.rem_euclid(3.6) < 0.27 {
			px.remove(0);
		}
		let shake = match (mood, tick % 4) {
			(Mood::Startled, 0) => -1,
			(Mood::Startled, 2) => 1,
			_ => 0,
		};

		let mut rows = Vec::with_capacity(usize::from(ROWS));
		for row in 0..usize::from(ROWS) {
			let mut cells = Vec::with_capacity(usize::from(COLS));
			for x in 0..usize::from(COLS) {
				let sx = x as i32 - shake;
				let top = pixel(&px, row * 2, sx, ember);
				let bottom = pixel(&px, row * 2 + 1, sx, ember);
				cells.push(match (top, bottom) {
					(None, _) => Cell::default(),
					(Some(t), None) => cell("▀", t, None),
					(Some(t), Some(b)) if t == b => cell("█", t, None),
					(Some(t), Some(b)) => cell("▀", t, Some(b)),
				});
			}
			rows.push(cells);
		}
		rows
	}

	/// Where the feet go on the box border: the column each one starts at, and its cells.
	pub fn feet() -> [(u16, [Cell; FOOT_W]); 2] {
		FOOT_X.map(|start| {
			let cells = std::array::from_fn(|i| {
				cell(
					"▀",
					if (start as usize + i).is_multiple_of(2) {
						LIGHT
					} else {
						SKIN
					},
					None,
				)
			});
			(start, cells)
		})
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

fn pulse(phase: f32) -> Color {
	mix(EMBER_DIM, EMBER_LIT, 0.5 + 0.5 * phase.sin())
}

fn pixel(px: &[Vec<Px>], y: usize, x: i32, ember: Color) -> Option<Color> {
	let row = px.get(y)?;
	let slot = usize::try_from(x).ok().and_then(|x| row.get(x))?;
	slot.color(ember)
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
	fn the_body_is_rectangular_and_the_feet_sit_under_it() {
		assert_eq!(BODY.len(), PH);
		assert!(BODY.iter().all(|r| r.chars().count() == PW));
		let feet = Mascot::feet();
		assert_eq!(feet.len(), FOOT_X.len());
		for (start, cells) in feet {
			assert!(usize::from(start) + cells.len() <= usize::from(COLS));
		}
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
