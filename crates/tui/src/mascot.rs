//! The refinery that stands in the window.
//!
//! Two sprites, both grids of palette keys one per pixel, drawn with half blocks: one pixel per
//! column and two per row.
//!
//! The **intro** is a whole scene, as wide as a terminal and twenty rows tall: a flare stack and
//! a distillation column at the left, spheres and a cooling tower in the middle, a furnace house
//! under a sawtooth roof at the right, and a gantry over the yard, with haze at the horizon and a
//! far skyline of dark steel behind them all. Three planes of steel, near to far, so it reads as
//! depth rather than as one flat silhouette. It fills the window until the user starts to type,
//! and then it dims and thins out of the way.
//!
//! The **icon** is the same works at the size of a margin note: a stack and a furnace house,
//! which the boot splash stands over the wordmark while the agent loads. The furnace house is
//! the face: its window is its eye and its firebox door is its mouth, and the door is the status
//! light: dark while idle, breathing while the agent thinks, quick while it works. While it
//! works the stack puffs smoke and the yard turns out product, a crate at a time, and both go
//! faster while subagents are out. Idle, nothing moves, and `Startled` lights the flare at the
//! top of the stack.
//!
//! Every animation starts when the works enter their mood, so a crate leaves the yard the moment
//! the agent starts to work. The works stand in the row of the rule they stand on: that row is
//! the upper half of its cells, and the rule shows wherever nothing stands.

use std::{cell::Cell as Clock, time::Instant};

use ratatui::{buffer::Cell, style::Color};

use super::theme::{
	ACCENT_ERR, ACCENT_OK, ACCENT_WARN, BORDER_DIM, DRAWER_BORDER, FLAME, TEXT_BODY,
	TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED, WINDOW,
};

/// The icon's size in terminal cells. The last row is shared with the rule it stands on.
pub(crate) const COLS: u16 = 24;
pub(crate) const ROWS: u16 = 6;

/// The intro's size in terminal cells. The last row is shared with the rule it stands on. It is
/// as wide as the terminal it is recorded on, and clips at the right on a narrower one.
pub(crate) const INTRO_COLS: u16 = 110;
pub(crate) const INTRO_ROWS: u16 = 20;

/// The darkest steel the scene draws. The far plane is mixed toward it, so the skyline behind
/// the works reads as distance rather than as more works.
const INK: Color = Color::Rgb(10, 12, 16);

const PLANT: [&str; 10] = [
	"........................",
	"........................",
	".NNNN...................",
	"..Nsm...NN..NN..N.......",
	"..Ns...NNN.NNN.NN.......",
	"..Nsm.NNNNNNNNNNN.......",
	"..Ns..nnnnnnnnnnns......",
	"..Nsm.nnwwwnnDDDns......",
	"..Ns..nnwwwnnDDDns......",
	"..Nsm.nnnnnnnDDDns......",
];
/// Where the icon stands on the rule, one pixel to a column.
const GROUND: &str = "..###.############......";
/// The mouth of the icon's stack: its rim. Smoke rises from the row above it.
const STACK_MOUTH: (usize, usize) = (2, 2);
/// Where the icon's flare burns: the row above its mouth.
const FLARE_ROW: usize = 1;
/// The first column of the icon's yard. A crate rolls from there to the edge and is gone.
const YARD: usize = 18;
/// How wide a crate is, in pixels.
const CRATE_COLS: usize = 3;

const INTRO: [&str; 38] = [
	"..............................................................................................................",
	"..............................................................................................................",
	"..............................................................................................................",
	"..............................................................................................................",
	"..............................................................................................................",
	"..............................................................................................................",
	"..............................................................................................................",
	"..............................................................................................................",
	"........NNNN..................................................................................................",
	".........Nsm..................................................................................................",
	".........Ns........w..........................................................................................",
	".........Nsm......NNN.........................................................................................",
	".........Ns......NNNNN......................................hnnnnnnnnnnnnnnns.................m...............",
	".........Nsm....NNNNNNN......................................Nnnnnnnnnnnnnns..................m...............",
	".......m.ms....Nnnnnnnnsm.....................................Nnnnnnnnnnnns...................m..NNNNNNNNNNNNN",
	".......mmwmmm..Nnnnnnnns................n.....................Nnnnnnnnnnnns...................m..mm.........m.",
	".........Ns....Nnnnnnnnsm............NNnnnss...................Nnnnnnnnnns........NN...NN...NNm..mm.NNNNNNN.m.",
	".........Nsm...Nnnnnnnns............NNnnnnsss...................Nnnnnnnns........NNN..NNN..NNNm.....Ns....N.m.",
	".........Ns...mNmnmnmnmsm..........NNNnnnnnsss...................Nnnnnns........NNNN.NNNN.NNNNmN....N.s...N.m.",
	".........Nsm..mmmmmmmmmm....NN.....NNNnnnnnsss......n.............Nnnns........NNNNNNNNNNNNNNNNN....N..s..N.m.",
	".........Ns....Nnnnnnnnsm..NNNN....NNNnwnnnsss...NNnnnss...M.......Nns.........nnnnnnnnnnnnnnnnns...N...s.N.m.",
	".........Nsm...Nnnnnnnns..Nnnnnsm..NNNnnnnnsss..NNnnnnsss.MmS......Nns.........nnnnnnnnnnnnnnnnns...N....sN.h.",
	"...MmS.m.ms....Nnnnnnnnsm.Nnnnns...NNNnnnnnsss.NNNnnnnnsssMmS.....Nnnns........nnnnnnnnnnnnnnnnns...N.....N...",
	"...MmS.mmmmmm..Nnnnnnnns..NnnnnsmM.NNNnnnnnsss.NNNnnnnnsssMmS.....Nnnns........nnnwwwnnnnnnwwwnns...N.....N...",
	".b.MmS...Ns...mNmnmnmnmsm.Nnnnns.mS.NNnnnnsss.bNNNnnnnnsssMmSb....Nnnnsb....b..nnnwwwnnnnnnwwwnns...Nb....N...",
	".b.MmS...Nsm..mmmmmmmmmm..NnnnnsmmSm.NNnnnssm.bNNNnnnnnsssMmSb..bNnnnnns..b.bMmnnnnnnnnnnnnnnnnns...Nb..b.N..b",
	".bbMmSbb.Ns.MSbNnnnnnnnsmmNmnmnm.mSmbbffnd..m.bNNNnnnnnsssMmSbb.bNnnnnns..b.bMmnnnnnnnnnnnnnnnnnsb..Nb..b.Nb.b",
	".bbMmSbb.NsmMSbNnnnnnnns.mmmmmmmmmSmbbffff..m.bbNNnnnnsssfMmSbb.Nnnnnnnns.b.bMmnnnnnnnnnnnnnnnnnsb.bNb..b.Nb.b",
	".bbMmSbbbNs.MSbNnnnnnnnsmbNnnnns.mSmbbffffbbm.bbmNNnnnssmfMmSbb.NnnnnnnnsffffMmnnnwwnnnnnnnnwwnnsbbbNbbbb.Nfff",
	"fffMmSbbbNsmMSbNnnnnnnns.bNnnnnsmmSmbbffffbbmbbbmbbbnbbfmfMmSbbNnnnnnnnnnsfdfMmnnnwwnnnnnnnnwwnnsbbbNbbbbbNfdf",
	"ffdMmSbmbms.MSmNmnmnmnmsmbNnnnns.mSmbbffffbbmbffmfffbbbfmfMmSbbNnnnnnnnnnsfffMmnnnnnnnnnnnnnnnnnsbbfNfffbbNfff",
	"fffMmSbmmmmmmSmmmmmmmmmm.bNnnnnsmmSmbbffffbbmbffmfffbbbfmfMmSbbNnnnnnnnnnsfffMmnnnnnnnDDDDDnnnnnsbbfNfffbbNfff",
	"fffMmSbbbNs.MSfNnnnnnnnsmbNnnnns.mSmbbffffbbmbffmfffbbbfmfMmSbNnnnnnnnnnnnsffMmnnnnnnnDDDDDnnnnnsbbfNfffbbNfff",
	"fffMmSbbbNsmMSfNnnnnnnns.bNnnnnsmmSmbbffffbbmbffmfffbbbfmfMmSbNnnnnnnnnnnnsffMmnnnnnnnDDDDDnnnnnsbbfNfffbbNfff",
	"fffMmSbbbNs.MSfNnnnnnnnsmbNnnnns.mSmbbffffbbmbffmfffbbbfmfMmSNnnnnnnnnnnnnnsfMmnnnnnnnDDDDDnnnnnsbbfNfffbbNfff",
	"fffMmSbbbNsmMSfNnnnnnnns.bNnnnnsmmSmbbffffbbmbffmfffbbbfmfMmSNnnnnnnnnnnnnnsfMmnnnnnnnDDDDDnnnnnsbbfNfffbbNfff",
	"fffMmSbbbNs.MSfNnnnnnnnsmbNnnnns.mSmbbffffbbmbffmfffbbbfmfMmNnnnnnnnnnnnnnnnsMmnnnnnnnDDDDDnnnnnsbbfNfffbbNfff",
	"fffMmSbbbNsmMSfNnnnnnnns.bNnnnnsmmSmbbffffbbmbffmfffbbbfmfMmNnnnnnnnnnnnnnnnsMmnnnnnnnDDDDDnnnnnsbbfNfffbbNfff",
];
/// Where the intro's works stand on the rule, one pixel to a column. The haze is not a work, so
/// the rule shows under it.
const INTRO_GROUND: &str = "######...###############..##########..####..#.######...##########################################..#####..####";
/// The mouth of the intro's flare stack: its rim.
const INTRO_MOUTH: (usize, usize) = (9, 8);
/// Where the intro's flare burns: the row above its mouth.
const INTRO_FLARE_ROW: usize = 7;

/// The column of a crate, and its colour.
type Crate = (usize, Color);

/// What the works are doing. [`Idle`](Mood::Idle) is the agent at rest, [`Ready`](Mood::Ready)
/// is the works up and waiting for the first prompt, the next four are the agent at work, and
/// the last two are brief reactions. The intro is drawn in `Ready` and the boot splash in
/// `Working` or `Pleased`; with the icon gone from the workbench nothing drives the rest, so
/// they are the sprite's own vocabulary, which its tests hold still to check.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mood {
	Idle,
	Ready,
	Thinking,
	Working,
	Watching,
	Sleeping,
	Startled,
	Pleased,
}

#[derive(Debug)]
pub(crate) struct Mascot {
	/// The mood being drawn, and when the works entered it.
	entered: Clock<Option<(Mood, Instant)>>,
	/// The same for the intro, which keeps its own clock so that both sprites can animate in the
	/// frames where one fades into the other.
	intro_entered: Clock<Option<(Mood, Instant)>>,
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
			intro_entered: Clock::new(None),
		}
	}

	/// The icon for this frame: [`ROWS`] rows of [`COLS`] cells. The last row is the
	/// rule it stands on, with the works' feet in it.
	pub fn frame(&self, mood: Mood, tick: usize) -> Vec<Vec<Cell>> {
		let (been, entered) = entered_for(self.entered.get(), mood, Instant::now());
		self.entered.set(entered);
		self.frame_at(mood, tick, been)
	}

	/// [`frame`](Self::frame) after the works have been in `mood` for `been` seconds, so a
	/// test can hold the clock still.
	fn frame_at(&self, mood: Mood, tick: usize, been: f32) -> Vec<Vec<Cell>> {
		let (plant, feet) = self.pixels(mood, tick, been);
		cells_of(&plant, &feet, COLS, ROWS)
	}

	/// The intro for this frame: [`INTRO_ROWS`] rows of [`INTRO_COLS`] cells. `fade` runs
	/// from 0, the scene whole, to 1, gone: the cells dim toward the ink and thin out, so
	/// whatever stands behind the scene comes through as it goes.
	pub fn intro_frame(&self, mood: Mood, tick: usize, fade: f32) -> Vec<Vec<Cell>> {
		let (been, entered) = entered_for(self.intro_entered.get(), mood, Instant::now());
		self.intro_entered.set(entered);
		let (plant, feet) = self.intro_pixels(mood, tick, been);
		let mut rows = cells_of(&plant, &feet, INTRO_COLS, INTRO_ROWS);
		if fade > 0.0 {
			for (y, row) in rows.iter_mut().enumerate() {
				for (x, cell) in row.iter_mut().enumerate() {
					// Each cell has its own moment to go, fixed, so the scene thins rather than blinks.
					let goes = 0.35 + 0.65 * ((x * 7 + y * 13) % 17) as f32 / 17.0;
					if fade >= goes {
						*cell = Cell::default();
					} else {
						dim_cell(cell, fade);
					}
				}
			}
		}
		rows
	}

	/// The rule it stands on, to the width given: one row of cells.
	pub fn rule(width: usize) -> Vec<Cell> {
		vec![rule(); width]
	}

	/// Every pixel of the icon, the rows above the rule, and its feet in the rule's row.
	fn pixels(
		&self,
		mood: Mood,
		tick: usize,
		been: f32,
	) -> (Vec<Vec<Option<Color>>>, Vec<Option<Color>>) {
		let (mut plant, mut feet) =
			pixels_from(&PLANT, GROUND, STACK_MOUTH, FLARE_ROW, mood, tick, been);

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

	/// Every pixel of the intro, the rows above the rule, and its feet in the rule's row. The
	/// intro has no yard: nothing is turned out before the first prompt.
	fn intro_pixels(
		&self,
		mood: Mood,
		tick: usize,
		been: f32,
	) -> (Vec<Vec<Option<Color>>>, Vec<Option<Color>>) {
		pixels_from(
			&INTRO,
			INTRO_GROUND,
			INTRO_MOUTH,
			INTRO_FLARE_ROW,
			mood,
			tick,
			been,
		)
	}
}

/// The cells of a sprite: `rows` rows of `cols` cells, the last of them the rule the works
/// stand on, with their feet in its upper half.
fn cells_of(
	plant: &[Vec<Option<Color>>],
	feet: &[Option<Color>],
	cols: u16,
	rows: u16,
) -> Vec<Vec<Cell>> {
	let mut out = Vec::with_capacity(usize::from(rows));
	for row in 0..usize::from(rows) {
		let on_rule = row + 1 == usize::from(rows);
		let mut cells = Vec::with_capacity(usize::from(cols));
		for x in 0..usize::from(cols) {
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
		out.push(cells);
	}
	out
}

/// Every pixel of a sprite from its grid, its ground, and where its stack and flare are.
fn pixels_from(
	grid: &[&str],
	ground: &str,
	mouth: (usize, usize),
	flare_row: usize,
	mood: Mood,
	tick: usize,
	been: f32,
) -> (Vec<Vec<Option<Color>>>, Vec<Option<Color>>) {
	let mut plant: Vec<Vec<Option<Color>>> = grid
		.iter()
		.map(|row| row.chars().map(|key| key_colour(key, mood, been)).collect())
		.collect();
	// The feet carry on the course the works stand on, so the base reads as one band.
	let bottom = plant[plant.len() - 1].clone();
	let feet: Vec<Option<Color>> = ground
		.chars()
		.enumerate()
		.map(|(x, foot)| (foot == '#').then(|| bottom[x]).flatten())
		.collect();

	// The stack puffs while the works run. A full puff is two pixels wide and leans with the
	// wind: a dimmer pixel beside it, downwind. A wisp is one.
	for puff in puffs_from(mouth, mood, been) {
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
		for x in [mouth.0 - 1, mouth.0, mouth.0 + 1] {
			plant[flare_row][x] = Some(ACCENT_WARN);
		}
		plant[flare_row - 1][mouth.0] = Some(if (tick / 2).is_multiple_of(2) {
			ACCENT_ERR
		} else {
			TEXT_BRIGHT
		});
	}

	(plant, feet)
}

/// The colour a palette key draws, in a mood.
fn key_colour(key: char, mood: Mood, been: f32) -> Option<Color> {
	Some(match key {
		// Haze at the horizon, and the far skyline behind the works.
		'b' => mix(INK, BORDER_DIM, 0.34),
		'f' => mix(BORDER_DIM, INK, 0.5),
		'd' => mix(WINDOW, INK, 0.55),
		// The middle plane: legs, pipe runs and gantries.
		'm' => BORDER_DIM,
		'M' => DRAWER_BORDER,
		'S' => mix(BORDER_DIM, INK, 0.3),
		// The works themselves, lit from the left.
		'n' => TEXT_DIM,
		'N' => TEXT_MUTED,
		'h' => TEXT_BODY,
		's' => mix(TEXT_DIM, BORDER_DIM, 0.45),
		'w' => WINDOW,
		'D' => door(mood, been),
		_ => return None,
	})
}

/// A cell of the intro on its way out: its colours drawn toward the ink.
fn dim_cell(cell: &mut Cell, fade: f32) {
	if cell.symbol() == " " {
		return;
	}
	let t = (fade / 0.75).clamp(0.0, 1.0);
	cell.set_fg(mix(cell.fg, INK, t));
	if cell.bg != Color::Reset {
		cell.set_bg(mix(cell.bg, INK, t));
	}
}

/// How long the works have been in `mood`: counted from when they entered it, which is now if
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
		Mood::Ready => glow(been * 1.6),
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
		Mood::Ready => Some((0.9, 1.9, 0.35)),
		Mood::Thinking => Some((0.6, 1.3, 0.45)),
		Mood::Working => Some((0.42, 0.42, 0.0)),
		Mood::Watching => Some((0.24, 0.24, 0.0)),
		Mood::Sleeping => Some((1.1, 2.6, 0.7)),
		Mood::Idle | Mood::Startled | Mood::Pleased => None,
	}
}

/// The puffs aloft above `mouth`: each rises a row in its time, drifts a column as it goes, and
/// is gone two rows up.
fn puffs_from(mouth: (usize, usize), mood: Mood, been: f32) -> Vec<Puff> {
	let Some((rise, every, thin)) = smoking(mood) else {
		return Vec::new();
	};
	let (mouth_x, mouth_y) = mouth;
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

/// The puffs aloft above the icon's stack. Only the tests name it: the sprites ask
/// [`puffs_from`](puffs_from) for their own mouth.
#[cfg(test)]
fn puffs(mood: Mood, been: f32) -> Vec<Puff> {
	puffs_from(STACK_MOUTH, mood, been)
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
		Mood::Idle | Mood::Ready | Mood::Thinking | Mood::Sleeping | Mood::Startled => {
			return Vec::new();
		}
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
