use std::collections::HashSet;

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

/// The moods in which the agent is busy.
const BUSY: [Mood; 4] = [
	Mood::Thinking,
	Mood::Working,
	Mood::Watching,
	Mood::Sleeping,
];

/// A moment every 70 ms through six seconds, so every animation is seen in every phase.
const MOMENTS: usize = 86;

fn moment(index: usize) -> f32 {
	index as f32 * 0.07 + 0.013
}

/// Cells of the sprite drawn in a colour.
fn lit(mascot: &Mascot, mood: Mood, tick: usize, colour: Color) -> usize {
	mascot
		.frame_at(mood, tick, 0.375)
		.iter()
		.flatten()
		.filter(|c| c.fg == colour)
		.count()
}

/// A pixel of the plant at `x` and `y` in the rows above the rule, as a test can name it.
fn pixel(plant: &[Vec<Option<Color>>], x: usize, y: usize) -> Option<Color> {
	plant.get(y).and_then(|row| row.get(x)).copied().flatten()
}

/// Where the puffs are, after `been` seconds in a mood.
fn aloft(mood: Mood, been: f32) -> Vec<(usize, usize)> {
	puffs(mood, been)
		.iter()
		.map(|puff| (puff.x, puff.y))
		.collect()
}

/// How many moments show a crate of a colour in the yard, after `been` seconds in a mood.
fn crates_in_the_yard(mascot: &Mascot, mood: Mood, colour: Color, been: f32) -> bool {
	let (plant, feet) = mascot.pixels(mood, 0, been);
	(YARD..usize::from(COLS))
		.any(|x| pixel(&plant, x, PLANT.len() - 1) == Some(colour) && feet[x] == Some(colour))
}

#[test]
fn the_sprite_keeps_its_size_in_every_mood() {
	let mascot = Mascot::new();
	for mood in MOODS {
		for tick in 0..8 {
			let rows = mascot.frame_at(mood, tick, 0.375);
			assert_eq!(rows.len(), usize::from(ROWS), "{mood:?}");
			assert!(
				rows.iter().all(|r| r.len() == usize::from(COLS)),
				"{mood:?} tick {tick}"
			);
		}
	}
}

#[test]
fn the_plant_is_rectangular_and_stands_only_where_it_has_feet() {
	assert_eq!(PLANT.len(), 2 * (usize::from(ROWS) - 1));
	assert!(PLANT.iter().all(|r| r.chars().count() == usize::from(COLS)));
	assert_eq!(GROUND.chars().count(), usize::from(COLS));
	let bottom = *PLANT.last().expect("the plant has a bottom row");
	for (x, foot) in GROUND.chars().enumerate() {
		let stands = foot != '.';
		assert_eq!(
			bottom.chars().nth(x) != Some('.'),
			stands,
			"column {x}: feet and floor disagree"
		);
	}
}

#[test]
fn the_plant_stands_in_the_rule_and_it_shows_between_its_bases() {
	let feet = GROUND.chars().filter(|c| *c != '.').count();
	let last = Mascot::new().frame_at(Mood::Idle, 0, 12.0).pop().unwrap();
	let standing = last.iter().filter(|c| c.symbol() == "▀").count();
	let showing = last.iter().filter(|c| c.symbol() == "─").count();
	assert_eq!(standing, feet);
	assert_eq!(standing + showing, usize::from(COLS));
}

#[test]
fn the_plant_is_still_and_dark_while_idle() {
	let mascot = Mascot::new();
	// Nothing in the accent, and nothing that moves: every idle frame is the first one.
	assert_eq!(lit(&mascot, Mood::Idle, 0, FLAME), 0);
	let first = mascot.frame_at(Mood::Idle, 0, 0.0);
	for index in 0..MOMENTS {
		for tick in [0, 1, 5] {
			assert_eq!(
				mascot.frame_at(Mood::Idle, tick, moment(index)),
				first,
				"tick {tick} at {} s",
				moment(index)
			);
		}
	}
	// The firebox is dark, where the agent is idle and where it waits a backoff out.
	for mood in [Mood::Idle, Mood::Sleeping] {
		let (plant, _) = mascot.pixels(mood, 0, 4.2);
		for (y, row) in PLANT.iter().enumerate() {
			for (x, key) in row.chars().enumerate() {
				if key == 'D' {
					assert_eq!(pixel(&plant, x, y), Some(BORDER_DIM), "{mood:?}");
				}
			}
		}
	}
}

#[test]
fn the_stack_smokes_while_the_agent_is_busy_and_not_otherwise() {
	let mascot = Mascot::new();
	// Idle, and in both reactions, nothing leaves the stack.
	for mood in [Mood::Idle, Mood::Startled, Mood::Pleased] {
		assert!(
			(0..MOMENTS).all(|index| puffs(mood, moment(index)).is_empty()),
			"{mood:?}"
		);
	}
	// Busy, a puff is always aloft, it is drawn, and it is not always the same one.
	for mood in BUSY {
		let mut seen = HashSet::new();
		let mut smoking = 0;
		for index in 0..MOMENTS {
			let been = moment(index);
			let (plant, _) = mascot.pixels(mood, 0, been);
			for puff in puffs(mood, been) {
				assert!(
					pixel(&plant, puff.x, puff.y).is_some(),
					"{mood:?} at {been}"
				);
			}
			smoking += usize::from(!aloft(mood, been).is_empty());
			seen.insert(aloft(mood, been));
		}
		assert!(smoking > MOMENTS / 2, "{mood:?}: the stack went cold");
		assert!(seen.len() > 1, "{mood:?}: the smoke does not move");
	}
}

#[test]
fn a_puff_rises_and_drifts_with_the_wind() {
	let (mouth_x, mouth_y) = STACK_MOUTH;
	// The moment the agent starts to work, a puff sits on the mouth of the stack, with one
	// above it.
	assert_eq!(
		aloft(Mood::Working, 0.0),
		[(mouth_x, mouth_y - 1), (mouth_x + 1, mouth_y - 2)]
	);
	// Then: one at the mouth's row, one above it and a column on.
	assert_eq!(
		aloft(Mood::Working, 0.05),
		[(mouth_x, mouth_y - 1), (mouth_x + 1, mouth_y - 2)]
	);
	assert_eq!(
		aloft(Mood::Working, 0.05 + 0.42 / 2.0),
		[(mouth_x + 1, mouth_y - 1), (mouth_x + 2, mouth_y - 2)]
	);
}

#[test]
fn every_animation_starts_when_the_plant_enters_its_mood() {
	let then = Instant::now();
	// The same mood: the clock runs from when it was entered.
	let later = then + Duration::from_millis(250);
	let (been, entered) = entered_for(Some((Mood::Thinking, then)), Mood::Thinking, later);
	assert_eq!(been, 0.25);
	assert_eq!(entered, Some((Mood::Thinking, then)));
	// Another mood: from now.
	assert_eq!(
		entered_for(Some((Mood::Thinking, then)), Mood::Working, then),
		(0.0, Some((Mood::Working, then)))
	);
	// And the first frame of all.
	assert_eq!(
		entered_for(None, Mood::Idle, then),
		(0.0, Some((Mood::Idle, then)))
	);
}

#[test]
fn a_full_puff_is_two_pixels_wide_and_a_wisp_is_one() {
	let mascot = Mascot::new();
	let (mouth_x, mouth_y) = STACK_MOUTH;
	// While the agent works, each puff is two pixels of one colour with a dimmer one downwind.
	let (plant, _) = mascot.pixels(Mood::Working, 0, 0.05);
	for (x, y) in [(mouth_x, mouth_y - 1), (mouth_x + 1, mouth_y - 2)] {
		let head = pixel(&plant, x, y).expect("the puff");
		assert_eq!(pixel(&plant, x + 1, y), Some(head), "the puff is two wide");
		let beside = pixel(&plant, x + 2, y).expect("the puff leans with the wind");
		assert_ne!(head, beside);
	}
	// While it thinks, a wisp is a single pixel.
	let (plant, _) = mascot.pixels(Mood::Thinking, 0, 0.0);
	assert_eq!(
		pixel(&plant, mouth_x, mouth_y - 1),
		Some(mix(TEXT_BRIGHT, BORDER_DIM, 0.45))
	);
	assert_eq!(pixel(&plant, mouth_x + 1, mouth_y - 1), None);
}

#[test]
fn product_leaves_the_yard_only_while_the_agent_works() {
	let mascot = Mascot::new();
	for mood in [Mood::Idle, Mood::Thinking, Mood::Sleeping, Mood::Startled] {
		assert!(
			!(0..MOMENTS).any(|index| {
				let been = moment(index);
				crates_in_the_yard(&mascot, mood, FLAME, been)
					|| crates_in_the_yard(&mascot, mood, ACCENT_OK, been)
			}),
			"{mood:?}"
		);
	}
	for mood in [Mood::Working, Mood::Watching] {
		assert!(
			(0..MOMENTS).any(|index| crates_in_the_yard(&mascot, mood, FLAME, moment(index))),
			"{mood:?}"
		);
	}
	// A finished turn ships what the yard holds in the colour of a thing done, and the yard
	// is empty again by the time the reaction ends.
	assert!(crates_in_the_yard(&mascot, Mood::Pleased, ACCENT_OK, 0.25));
	assert!(!crates_in_the_yard(&mascot, Mood::Pleased, ACCENT_OK, 0.9));
}

#[test]
fn a_crate_rolls_to_the_edge_and_is_gone() {
	let crates_at = |been: f32| {
		crates(Mood::Working, been)
			.iter()
			.map(|(x, _)| *x)
			.collect::<Vec<_>>()
	};
	// The moment the agent starts to work, a crate stands at the mouth of the yard.
	assert_eq!(crates_at(0.0), [YARD]);
	assert_eq!(crates_at(0.01 + 0.13 * 3.0), [YARD + 3]);
	// Off the edge, and before the next one has left.
	assert!(crates_at(0.01 + 0.13 * 6.0).is_empty());
}

#[test]
fn an_error_lights_the_flare_above_the_stack() {
	let mascot = Mascot::new();
	let (idle, _) = mascot.pixels(Mood::Idle, 0, 1.0);
	assert_eq!(pixel(&idle, STACK_MOUTH.0, FLARE_ROW), None);
	for tick in [0, 1] {
		let (lit, _) = mascot.pixels(Mood::Startled, tick, 1.0);
		for x in [STACK_MOUTH.0 - 1, STACK_MOUTH.0] {
			assert_eq!(pixel(&lit, x, FLARE_ROW), Some(ACCENT_WARN));
		}
	}
	// The flame on top flickers between two colours, each held for two frames.
	let (first, _) = mascot.pixels(Mood::Startled, 0, 1.0);
	let (held, _) = mascot.pixels(Mood::Startled, 1, 1.0);
	let (second, _) = mascot.pixels(Mood::Startled, 2, 1.0);
	assert_eq!(
		pixel(&first, STACK_MOUTH.0, FLARE_ROW - 1),
		pixel(&held, STACK_MOUTH.0, FLARE_ROW - 1)
	);
	assert_ne!(
		pixel(&first, STACK_MOUTH.0, FLARE_ROW - 1),
		pixel(&second, STACK_MOUTH.0, FLARE_ROW - 1)
	);
}
